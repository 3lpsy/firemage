use super::{Catalog, Publication};
use crate::Runtime;
use firemage_wire::FileAssetUpload;
use sea_orm::TransactionTrait;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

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

struct GateBytes {
    calls: AtomicUsize,
    reached: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}
impl AsRef<[u8]> for GateBytes {
    fn as_ref(&self) -> &[u8] {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 2 {
            self.reached
                .lock()
                .unwrap()
                .take()
                .unwrap()
                .send(())
                .unwrap();
            self.release.lock().unwrap().recv().unwrap();
        }
        b"durable bytes"
    }
}

#[tokio::test]
async fn cancelled_asset_publication_retains_lock_until_metadata_commit() {
    for cancel_before_publish in [true, false] {
        let (_directory, runtime, owner) = fixture().await;
        let (reached, wait) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel();
        let bytes = GateBytes {
            calls: AtomicUsize::new(0),
            reached: Mutex::new(Some(reached)),
            release: Mutex::new(released),
        };
        let request = tokio::spawn({
            let (runtime, owner) = (runtime.clone(), owner.clone());
            async move {
                runtime
                    .upload_file_asset(
                        &owner,
                        FileAssetUpload {
                            alias: "kept".into(),
                            filename: "kept.txt".into(),
                        },
                        bytes,
                    )
                    .await
            }
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), wait)
            .await
            .unwrap()
            .unwrap();
        let transaction = runtime.db.begin().await.unwrap();
        if cancel_before_publish {
            request.abort();
        }
        release.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if !runtime.file_catalog().unwrap().list().unwrap().is_empty() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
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
        runtime.recover_catalog_publications().await.unwrap();
        let _guard = runtime.lock("file-assets").await;
        let assets = runtime.file_assets(&owner).await.unwrap();
        assert_eq!(assets.len(), 1);
        assert_eq!(
            runtime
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
}

#[tokio::test]
async fn publication_recovery_removes_only_recorded_unreferenced_files() {
    let (_directory, runtime, owner) = fixture().await;
    let current = runtime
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
    let catalog = runtime.file_catalog().unwrap();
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
    runtime.recover_catalog_publications().await.unwrap();
    assert!(catalog.file(&abandoned).is_err());
    assert!(catalog.file(&unrelated).is_ok());
    assert_eq!(
        runtime
            .file_asset_content(&owner, &current.id)
            .await
            .unwrap(),
        b"current"
    );
    assert!(!snapshots.join(snapshot).exists());
    assert!(snapshots.join(other_snapshot).exists());
    runtime.recover_catalog_publications().await.unwrap();
}

#[tokio::test]
async fn replacement_recovery_keeps_committed_bytes_and_removes_previous_storage() {
    let (_directory, runtime, owner) = fixture().await;
    let current = runtime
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
    let catalog = runtime.file_catalog().unwrap();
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
    runtime.recover_catalog_publications().await.unwrap();
    assert!(catalog.file(&current.id).is_err());
    assert_eq!(
        runtime
            .file_asset_content(&owner, &current.id)
            .await
            .unwrap(),
        b"new"
    );
}
