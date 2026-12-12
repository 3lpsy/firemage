use crate::Runtime;
use firemage_runtime_catalog::{Catalog, Publication};
use sea_orm::TransactionTrait;
use serde_json::json;

#[tokio::test]
async fn cancelled_snapshot_waiter_retains_archive_through_metadata_commit() {
    for valid_owner in [true, false] {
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
                ..Default::default()
            },
        );
        let snapshots = runtime.snapshot_directory().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let name = format!("{id}.fmsnap");
        let journal = Publication::begin(&runtime, Catalog::Snapshots, vec![name.clone()]).unwrap();
        std::fs::write(snapshots.join(&name), b"archive").unwrap();
        let row = firemage_orm::snapshots::Model {
            id:id.clone(), owner_id:if valid_owner { owner.clone() } else { uuid::Uuid::new_v4().to_string() },
            alias:"saved".into(), source_vm_id:None, source_vm_name:"original".into(),
            created_at:1, size_bytes:7, expanded_bytes:7, sha256:"0".repeat(64), trusted:false,
            manifest:json!({"version":1,"source_vm_name":"original","architecture":"x86_64","firecracker_version":"1.16.1",
                "spec":{"name":"original"},"network":null,"gateway_mac":null,"files":{}}).to_string(),
        };
        let guard = runtime.lock("snapshot-library").await;
        let transaction = runtime.db.begin().await.unwrap();
        let publication = runtime.commit_snapshot_publication(guard, journal, row);
        let waiter = tokio::spawn(publication);
        waiter.abort();
        let _ = waiter.await;
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(30),
                runtime.lock("snapshot-library")
            )
            .await
            .is_err()
        );
        transaction.rollback().await.unwrap();
        firemage_runtime_catalog::recover_catalog_publications(&runtime)
            .await
            .unwrap();
        let _guard = runtime.lock("snapshot-library").await;
        assert_eq!(snapshots.join(&name).exists(), valid_owner);
        assert_eq!(
            firemage_queries::snapshot(&runtime.db, &owner, &id)
                .await
                .is_ok(),
            valid_owner
        );
    }
}
