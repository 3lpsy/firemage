use crate::Runtime;
use firemage_runtime_catalog::{Catalog, Publication};
use firemage_wire::FileAssetUpload;
use sea_orm::TransactionTrait;

async fn fixture() -> (tempfile::TempDir, Runtime, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "publisher".into(), None, true, None)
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
    (directory, runtime, owner)
}

// Yields the first half, then waits for `release` before the rest, so a test can act mid-upload.
fn gated(release: tokio::sync::oneshot::Receiver<()>) -> firemage_runtime_file_assets::Upload {
    use futures_util::StreamExt;
    let first = futures_util::stream::once(async {
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"durable "))
    });
    let rest = futures_util::stream::once(async move {
        release.await.map_err(std::io::Error::other)?;
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"bytes"))
    });
    firemage_runtime_file_assets::Upload::stream(first.chain(rest))
}

fn upload(
    runtime: &Runtime,
    owner: &str,
    body: firemage_runtime_file_assets::Upload,
) -> tokio::task::JoinHandle<anyhow::Result<firemage_wire::FileAsset>> {
    let (runtime, owner) = (runtime.clone(), owner.to_owned());
    tokio::spawn(async move {
        let input = FileAssetUpload {
            alias: "kept".into(),
            filename: "kept.txt".into(),
        };
        runtime
            .assets()
            .upload_file_asset(&owner, input, body)
            .await
    })
}

// Waits until something else holds the lock, without keeping it.
async fn lock_taken(runtime: &Runtime) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Ok(guard) = tokio::time::timeout(
            std::time::Duration::from_millis(10),
            runtime.lock("file-assets"),
        )
        .await
        {
            drop(guard);
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn streaming_upload_leaves_the_lock_free_and_a_cancelled_one_leaves_nothing() {
    let (_directory, runtime, owner) = fixture().await;
    let (release, released) = tokio::sync::oneshot::channel();
    let request = upload(&runtime, &owner, gated(released));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !has_import_temporary(&runtime) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.lock("file-assets"),
    )
    .await
    .expect("staging must not hold the file-assets lock");
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    drop(release);
    assert!(!has_import_temporary(&runtime));
    assert!(
        runtime
            .assets()
            .file_assets(&owner)
            .await
            .unwrap()
            .is_empty()
    );
}

fn has_import_temporary(runtime: &Runtime) -> bool {
    std::fs::read_dir(runtime.config.asset_dir())
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .as_encoded_bytes()
                    .starts_with(b".import-")
            })
        })
        .unwrap_or(false)
}

#[tokio::test]
async fn cancelled_asset_publication_retains_lock_until_metadata_commit() {
    let (_directory, runtime, owner) = fixture().await;
    let (release, released) = tokio::sync::oneshot::channel();
    let request = upload(&runtime, &owner, gated(released));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !has_import_temporary(&runtime) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    // The open transaction holds the only connection, so publication stops at its recheck.
    let transaction = runtime.db.begin().await.unwrap();
    release.send(()).unwrap();
    lock_taken(&runtime).await;
    request.abort();
    let _ = request.await;
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(30),
            runtime.lock("file-assets")
        )
        .await
        .is_err()
    );
    transaction.rollback().await.unwrap();
    // Recovery waits for in-flight ownership and must not reap its newly committed file.
    firemage_runtime_catalog::recover_catalog_publications(&runtime)
        .await
        .unwrap();
    let _guard = runtime.lock("file-assets").await;
    let assets = runtime.assets().file_assets(&owner).await.unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(
        runtime
            .assets()
            .file_asset_content_locked(&owner, &assets[0].id)
            .await
            .unwrap(),
        b"durable bytes"
    );
    assert_eq!(
        std::fs::read_dir(runtime.config.data_dir().join("catalog-publications"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn publication_recovery_removes_only_recorded_unreferenced_files() {
    let (_directory, runtime, owner) = fixture().await;
    let current = runtime
        .assets()
        .upload_file_asset(
            &owner,
            FileAssetUpload {
                alias: "current".into(),
                filename: "current.txt".into(),
            },
            b"current".to_vec(),
        )
        .await
        .unwrap();
    let catalog = runtime.assets().file_catalog().unwrap();
    let abandoned = uuid::Uuid::new_v4().to_string();
    let unrelated = uuid::Uuid::new_v4().to_string();
    catalog.upload(&abandoned, b"abandoned").unwrap();
    catalog
        .upload(&unrelated, b"someone else's unlisted file")
        .unwrap();
    let _intent = Publication::begin(
        &runtime,
        Catalog::Assets,
        vec![abandoned.clone(), current.id.clone()],
    )
    .unwrap();
    let snapshots = runtime.snapshot_directory().unwrap();
    let snapshot = format!("{}.fmsnap", uuid::Uuid::new_v4());
    let other_snapshot = format!("{}.fmsnap", uuid::Uuid::new_v4());
    std::fs::write(snapshots.join(&snapshot), b"abandoned").unwrap();
    std::fs::write(snapshots.join(&other_snapshot), b"shared directory").unwrap();
    let _snapshot_intent =
        Publication::begin(&runtime, Catalog::Snapshots, vec![snapshot.clone()]).unwrap();
    firemage_runtime_catalog::recover_catalog_publications(&runtime)
        .await
        .unwrap();
    assert!(catalog.file(&abandoned).is_err());
    assert!(catalog.file(&unrelated).is_ok());
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &current.id)
            .await
            .unwrap(),
        b"current"
    );
    assert!(!snapshots.join(snapshot).exists());
    assert!(snapshots.join(other_snapshot).exists());
    firemage_runtime_catalog::recover_catalog_publications(&runtime)
        .await
        .unwrap();
}

#[tokio::test]
async fn replacement_recovery_keeps_committed_bytes_and_removes_previous_storage() {
    let (_directory, runtime, owner) = fixture().await;
    let current = runtime
        .assets()
        .upload_file_asset(
            &owner,
            FileAssetUpload {
                alias: "replace".into(),
                filename: "replace.txt".into(),
            },
            b"old".to_vec(),
        )
        .await
        .unwrap();
    let name = uuid::Uuid::new_v4().to_string();
    let catalog = runtime.assets().file_catalog().unwrap();
    let _intent = Publication::begin(
        &runtime,
        Catalog::Assets,
        vec![name.clone(), current.id.clone()],
    )
    .unwrap();
    catalog.upload(&name, b"new").unwrap();
    firemage_queries::replace_file_asset(
        &runtime.db,
        &owner,
        &current.id,
        firemage_queries::ReplacedContent {
            is_active: None,
            host_keys: None,
            authorization: None,
            source: None,
            expected_source: None,
            filename: None,
            storage_name: &name,
            size_bytes: 3,
            sha256: &hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"new")),
            updated_at: firemage_queries::now(),
        },
    )
    .await
    .unwrap();
    firemage_runtime_catalog::recover_catalog_publications(&runtime)
        .await
        .unwrap();
    assert!(catalog.file(&current.id).is_err());
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &current.id)
            .await
            .unwrap(),
        b"new"
    );
}
