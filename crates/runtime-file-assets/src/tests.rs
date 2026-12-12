use crate::FileAssets;
use firemage_runtime_host::Core;
use firemage_runtime_test_support::TestHost;
use firemage_wire::{FileAssetReplace, FileAssetUpload, VmSpec};
use serde_json::json;

pub(crate) trait Assets {
    fn assets(&self) -> FileAssets<'_>;
}
impl Assets for TestHost {
    fn assets(&self) -> FileAssets<'_> {
        FileAssets::new(self)
    }
}

pub(super) async fn fixture() -> (tempfile::TempDir, TestHost, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut owners = Vec::new();
    for name in ["owner", "other"] {
        owners.push(
            firemage_queries::add_user(&db, name.into(), None, true, None)
                .await
                .unwrap()
                .id,
        );
    }
    let runtime = TestHost::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("assets")),
            kernel_dir: Some(directory.path().join("kernels")),
            ..Default::default()
        },
    );
    (directory, runtime, owners.remove(0), owners.remove(0))
}

pub(super) fn upload(alias: &str) -> FileAssetUpload {
    FileAssetUpload {
        alias: alias.into(),
        filename: "config.json".into(),
    }
}

fn attached(id: &str) -> VmSpec {
    serde_json::from_value(json!({
        "name": "review",
        "attachments": [{"asset_id": id, "destination": "/root/.config/review.json",
                         "uid": 1000, "gid": 1001, "mode": 384}]
    }))
    .unwrap()
}

#[tokio::test]
async fn downloads_stream_without_the_catalog_lock_and_fail_when_the_file_changed() {
    use tokio::io::AsyncReadExt;
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("download"), b"stored bytes".to_vec())
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .file_asset_download(&other, &asset.id)
            .await
            .is_err()
    );
    let mut download = runtime
        .assets()
        .file_asset_download(&owner, &asset.id)
        .await
        .unwrap();
    assert_eq!((download.size_bytes, &download.sha256), (12, &asset.sha256));
    assert!(runtime.try_lock("file-assets").await.is_some());
    let mut bytes = Vec::new();
    download.content.read_to_end(&mut bytes).await.unwrap();
    assert_eq!(bytes, b"stored bytes");
    let mut download = runtime
        .assets()
        .file_asset_download(&owner, &asset.id)
        .await
        .unwrap();
    std::fs::write(runtime.config.asset_dir().join(&asset.id), b"altered bytes").unwrap();
    let mut tail = Vec::new();
    let error = download.content.read_to_end(&mut tail).await.unwrap_err();
    assert!(error.to_string().contains("changed on disk"), "{error}");
    assert!(tail.is_empty(), "a failed read handed back bytes");
}

#[tokio::test]
async fn full_size_assets_fit_boot_budget_without_large_test_allocations() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("large"), vec![])
        .await
        .unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(runtime.config.asset_dir().join(&asset.id))
        .unwrap();
    file.set_len(runtime.config.asset_max_bytes()).unwrap();
    firemage_queries::delete_file_asset(&runtime.db, &owner, &asset.id)
        .await
        .unwrap();
    firemage_queries::insert_file_asset(
        &runtime.db,
        firemage_orm::file_assets::Model {
            id: asset.id.clone(),
            owner_id: owner.clone(),
            alias: asset.alias,
            filename: asset.filename,
            storage_name: None,
            size_bytes: runtime.config.asset_max_bytes() as i64,
            sha256: asset.sha256,
            created_at: asset.created_at,
            updated_at: asset.updated_at,
        },
    )
    .await
    .unwrap();
    let mut spec = attached(&asset.id);
    spec.userdata = Some("echo ready".into());
    runtime
        .assets()
        .validate_asset_attachments(&owner, &spec)
        .await
        .unwrap();
    let mut second = spec.attachments[0].clone();
    second.destination = "/root/second-file".into();
    spec.attachments.push(second);
    assert!(
        runtime
            .assets()
            .validate_asset_attachments(&owner, &spec)
            .await
            .unwrap_err()
            .to_string()
            .contains("combined guest boot inputs exceed")
    );
}

#[tokio::test]
async fn lowering_upload_limit_still_allows_deleting_unreferenced_assets() {
    let (_directory, mut runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("old"), vec![0; 5])
        .await
        .unwrap();
    runtime.config.asset_max_bytes = Some(4);
    runtime
        .assets()
        .delete_file_asset(&owner, &asset.id)
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .file_assets(&owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!runtime.config.asset_dir().join(asset.id).exists());
}

#[tokio::test]
async fn deleting_an_asset_whose_file_is_gone_still_removes_the_row() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("lost"), vec![1])
        .await
        .unwrap();
    std::fs::remove_file(runtime.config.asset_dir().join(&asset.id)).unwrap();
    runtime
        .assets()
        .delete_file_asset(&owner, &asset.id)
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .file_assets(&owner)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn server_files_register_once_with_unique_aliases_and_keep_their_disk_names() {
    let (_directory, runtime, owner, other) = fixture().await;
    runtime
        .assets()
        .upload_file_asset(&owner, upload("config-json"), b"existing".to_vec())
        .await
        .unwrap();
    let foreign = runtime
        .assets()
        .upload_file_asset(&other, upload("foreign"), b"foreign".to_vec())
        .await
        .unwrap();
    let path = runtime.config.asset_dir().join("config.json");
    std::fs::write(&path, b"server file").unwrap();
    let rows = runtime.assets().refresh_file_assets(&owner).await.unwrap();
    assert_eq!(rows.len(), 2);
    let imported = rows
        .iter()
        .find(|row| row.alias == "config-json-1")
        .unwrap();
    assert_eq!(imported.filename, "config.json");
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &imported.id)
            .await
            .unwrap(),
        b"server file"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"server file");
    assert!(
        runtime
            .assets()
            .file_asset_content(&owner, &foreign.id)
            .await
            .is_err()
    );
    assert_eq!(
        runtime.assets().refresh_file_assets(&owner).await.unwrap(),
        rows
    );
    runtime
        .assets()
        .validate_asset_attachments(&owner, &attached(&imported.id))
        .await
        .unwrap();
    runtime
        .assets()
        .delete_file_asset(&owner, &imported.id)
        .await
        .unwrap();
    assert!(!path.exists());
    assert_eq!(
        runtime
            .assets()
            .refresh_file_assets(&owner)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn discovery_never_adopts_orphan_managed_uploads() {
    let (_directory, runtime, owner, other) = fixture().await;
    let registered = runtime
        .assets()
        .upload_file_asset(&owner, upload("registered"), b"owned".to_vec())
        .await
        .unwrap();
    let orphan = uuid::Uuid::new_v4().to_string();
    let path = runtime.config.asset_dir().join(&orphan);
    std::fs::write(&path, b"interrupted private upload").unwrap();
    std::fs::write(
        runtime.config.asset_dir().join("manual.txt"),
        b"server file",
    )
    .unwrap();

    let foreign = runtime.assets().refresh_file_assets(&other).await.unwrap();
    assert_eq!(foreign.len(), 1);
    assert_eq!(foreign[0].filename, "manual.txt");
    assert_eq!(
        runtime.assets().refresh_file_assets(&owner).await.unwrap(),
        vec![registered.clone()]
    );
    for admin in [&owner, &other] {
        assert!(
            runtime
                .assets()
                .file_asset_content(admin, &orphan)
                .await
                .is_err()
        );
    }
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &registered.id)
            .await
            .unwrap(),
        b"owned"
    );
    assert_eq!(std::fs::read(path).unwrap(), b"interrupted private upload");
}

#[tokio::test]
async fn failed_replace_keeps_the_previous_content_usable() {
    use sea_orm::ConnectionTrait;
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("config"), vec![1, 2])
        .await
        .unwrap();
    runtime
        .db
        .execute_unprepared(
            "CREATE TRIGGER refuse_replace BEFORE UPDATE ON file_assets \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    assert!(
        runtime
            .assets()
            .replace_file_asset(&owner, &asset.id, replace, vec![7, 8, 9])
            .await
            .is_err()
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        [1, 2]
    );
    let files = std::fs::read_dir(runtime.config.asset_dir())
        .unwrap()
        .count();
    assert_eq!(files, 1, "a failed replace left its bytes behind");
    runtime
        .db
        .execute_unprepared("DROP TRIGGER refuse_replace")
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    runtime
        .assets()
        .replace_file_asset(&owner, &asset.id, replace, vec![7, 8, 9])
        .await
        .unwrap();
    let files = std::fs::read_dir(runtime.config.asset_dir())
        .unwrap()
        .count();
    assert_eq!(files, 1, "the replaced bytes stayed on disk");
}

#[tokio::test]
async fn a_legacy_alias_keeps_working_while_new_ones_follow_the_rule() {
    let (_directory, runtime, owner, _) = fixture().await;
    let error = runtime
        .assets()
        .upload_file_asset(&owner, upload("a_b"), vec![1])
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "asset alias must be 1-63 letters, digits or dashes, starting and ending with a letter or digit"
    );
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("config"), vec![1])
        .await
        .unwrap();
    firemage_queries::alias_file_asset(&runtime.db, &owner, &asset.id, "app.env")
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .alias_file_asset(&owner, &asset.id, "a_b")
            .await
            .is_err()
    );
    runtime
        .assets()
        .alias_file_asset(&owner, &asset.id, "app.env")
        .await
        .unwrap();
    let replace = FileAssetReplace { filename: None };
    let replaced = runtime
        .assets()
        .replace_file_asset(&owner, &asset.id, replace, vec![2])
        .await
        .unwrap();
    assert_eq!(replaced.alias, "app.env");
    runtime
        .assets()
        .alias_file_asset(&owner, &asset.id, "app-env")
        .await
        .unwrap();
}

mod identity;

#[tokio::test]
async fn refresh_rejects_uploaded_assets_and_cancelled_wait_does_not_block_on_manual_fetch() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("refresh"), b"old".to_vec())
        .await
        .unwrap();
    assert!(
        runtime
            .assets()
            .refresh_file_asset(&owner, &asset.id)
            .await
            .is_err()
    );
    let _held = runtime
        .lock(&format!("asset-fetch:{owner}:{}", asset.id))
        .await;
    let cancel = tokio_util::sync::CancellationToken::new();
    cancel.cancel();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        runtime
            .assets()
            .refresh_asset_source(&owner, &asset.id, None, Some(cancel)),
    )
    .await
    .unwrap();
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"old"
    );
}

mod deletion;
