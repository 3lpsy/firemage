use super::{fixture, upload};
use firemage_wire::FileAssetReplace;

#[tokio::test]
async fn failed_asset_unlink_is_recovered_without_removing_unrelated_bytes() {
    for replace in [false, true] {
        let (directory, runtime, owner, _) = fixture().await;
        let asset = runtime
            .upload_file_asset(&owner, upload("delete"), b"original".to_vec())
            .await
            .unwrap();
        if replace {
            runtime
                .replace_file_asset(
                    &owner,
                    &asset.id,
                    FileAssetReplace { filename: None },
                    b"replacement".to_vec(),
                )
                .await
                .unwrap();
        }
        let stored = firemage_queries::file_asset(&runtime.db, &owner, &asset.id)
            .await
            .unwrap();
        let path = runtime
            .config
            .asset_dir()
            .join(stored.storage_name.as_deref().unwrap_or(&asset.id));
        let held = directory.path().join("held-link");
        // Catalog removal refuses multiply linked files; this fails after the row commit.
        std::fs::hard_link(&path, &held).unwrap();
        assert!(runtime.delete_file_asset(&owner, &asset.id).await.is_err());
        assert!(runtime.file_asset(&owner, &asset.id).await.is_err());
        assert!(path.exists());
        let unrelated = runtime
            .config
            .asset_dir()
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::write(&unrelated, b"unlisted shared file").unwrap();
        let reopened = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
        drop(runtime);
        assert!(reopened.recover_catalog_publications().await.is_err());
        std::fs::remove_file(held).unwrap();
        reopened.recover_catalog_publications().await.unwrap();
        assert!(
            !path.exists(),
            "committed deletion lost its cleanup ownership"
        );
        assert_eq!(std::fs::read(unrelated).unwrap(), b"unlisted shared file");
        reopened.recover_catalog_publications().await.unwrap();
    }
}

#[tokio::test]
async fn refused_asset_delete_keeps_catalog_bytes_through_recovery() {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .upload_file_asset(&owner, upload("kept"), b"keep me".to_vec())
        .await
        .unwrap();
    runtime
        .db
        .execute(Statement::from_string(
            DbBackend::Sqlite,
            "CREATE TRIGGER refuse_delete BEFORE DELETE ON file_assets \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        ))
        .await
        .unwrap();
    assert!(runtime.delete_file_asset(&owner, &asset.id).await.is_err());
    runtime.recover_catalog_publications().await.unwrap();
    assert_eq!(
        runtime.file_asset_content(&owner, &asset.id).await.unwrap(),
        b"keep me"
    );
}
