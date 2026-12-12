use crate::Runtime;
use firemage_wire::FileAssetUpload;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn offline_edit_keeps_asset_validation_valid_until_saved() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "editor".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("assets")),
            ..Default::default()
        },
    );
    let asset = runtime
        .assets()
        .upload_file_asset(
            &owner,
            FileAssetUpload {
                alias: "input".into(),
                filename: "input.txt".into(),
            },
            b"input".to_vec(),
        )
        .await
        .unwrap();
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name": "editor"})).unwrap(),
        )
        .await
        .unwrap();
    let mut spec = vm.spec;
    spec.attachments = serde_json::from_value(json!([
        {"asset_id": asset.id, "destination": "/workspace/input"}
    ]))
    .unwrap();

    // Pause normalization after it takes the asset lock, then pause the later state check.
    let kernels = runtime.lock("kernels").await;
    let update = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        async move { runtime.update(&owner, &id, spec).await }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.try_lock("file-assets").await.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let children = runtime.children.lock().await;
    drop(kernels);
    let mut deletion = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), asset.id.clone());
        async move { runtime.assets().delete_file_asset(&owner, &id).await }
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(500), &mut deletion)
            .await
            .is_err()
    );
    drop(children);
    let saved = tokio::time::timeout(Duration::from_secs(5), update)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let error = tokio::time::timeout(Duration::from_secs(5), deletion)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("asset is used by"), "{error:#}");
    assert_eq!(saved.spec.attachments[0].asset_id, asset.id);
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"input"
    );
}
