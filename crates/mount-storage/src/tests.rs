mod caching;
mod cancellation;
mod fixture;
mod ignore_exceptions;
mod include;
mod legacy_topology;
mod metadata_gc;
mod proxy;
mod routed;
mod topology;
mod transfer;
use crate::*;
use firemage_credentials::{ProviderSource, Resolver};
use firemage_mount_types::{Entry, EntryKind, Limits, RelativePath, S3Backend};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};
struct Secrets;
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for Secrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        Ok(format!("value-{name}").into())
    }
}
async fn storage() -> (S3Storage, tokio::task::JoinHandle<()>) {
    let (endpoint, task) = fixture::start().await;
    (storage_at(endpoint).await, task)
}
async fn storage_at(endpoint: String) -> S3Storage {
    let grant = StorageGrant {
        include: firemage_mount_types::default_include_patterns(),
        mount_id: uuid::Uuid::new_v4().to_string(),
        epoch: 1,
        backend: S3Backend::Garage,
        endpoint,
        region: "garage".into(),
        bucket: "files".into(),
        prefix: "shared".into(),
        provider: ProviderSource::StoredAws {
            access_key_secret: "access".into(),
            secret_key_secret: "secret".into(),
            session_token_secret: None,
        },
        limits: Limits::default(),
        ignore: Vec::new(),
        allow_http: true,
        allow_private: true,
        allow_uncoordinated_writes: false,
    };
    S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap()
}
fn file(bytes: &[u8]) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        },
        mode: 0o644,
        hardlink: None,
        xattrs: Default::default(),
        modified_ns: None,
    }
}
#[tokio::test]
async fn objects_round_trip_and_reject_stale_replacement() {
    let (mut storage, task) = storage().await;
    storage.ensure_namespace().await.unwrap();
    let caps = storage.verify_capabilities().await.unwrap();
    assert!(caps.conditional_put && caps.conditional_delete && caps.conditional_complete);
    let path = RelativePath::new("dir/space %é".as_bytes()).unwrap();
    let mut first = file(b"first");
    first.xattrs.insert("user.project".into(), vec![42; 2048]);
    storage
        .apply(&path, None, &first, &mut b"first".as_slice())
        .await
        .unwrap();
    assert_eq!(storage.scan().await.unwrap().get(&path), Some(&first));
    let mut read = Vec::new();
    storage.read(&path, &first, &mut read).await.unwrap();
    assert_eq!(read, b"first");
    let second = file(b"second");
    storage
        .apply(&path, Some(&first), &second, &mut b"second".as_slice())
        .await
        .unwrap();
    assert!(
        storage
            .apply(&path, Some(&first), &first, &mut b"first".as_slice())
            .await
            .is_err()
    );
    storage.remove(&path, &second).await.unwrap();
    assert!(storage.scan().await.unwrap().is_empty());
    task.abort();
}
#[tokio::test]
async fn multipart_streams_verify_bytes_and_clean_journal() {
    let (mut storage, task) = storage().await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let path = RelativePath::new(b"large".as_slice()).unwrap();
    let data = vec![0x53; 9 * 1024 * 1024];
    let entry = file(&data);
    storage
        .apply(&path, None, &entry, &mut data.as_slice())
        .await
        .unwrap();
    let mut read = Vec::new();
    storage.read(&path, &entry, &mut read).await.unwrap();
    assert_eq!(read, data);
    storage.recover_uploads().await.unwrap();
    let wrong = file(b"wrong");
    assert!(
        storage
            .apply(
                &RelativePath::new(b"wrong".as_slice()).unwrap(),
                None,
                &wrong,
                &mut b"other".as_slice()
            )
            .await
            .is_err()
    );
    task.abort();
}
#[tokio::test]
async fn revoked_storage_never_makes_a_request() {
    let (storage, task) = storage().await;
    let lease = StorageLease::new(1).unwrap();
    let broker = StorageBroker::new(storage, lease.clone()).unwrap();
    lease.revoke();
    assert!(
        broker
            .execute(
                BrokerRequest {
                    epoch: 1,
                    operation: BrokerOperation::Scan
                },
                &mut std::io::empty(),
                &mut std::io::sink()
            )
            .await
            .is_err()
    );
    task.abort();
}
#[tokio::test]
async fn another_mount_cannot_claim_existing_namespace() {
    let (storage, task) = storage().await;
    storage.ensure_namespace().await.unwrap();
    let mut grant = storage.grant.clone();
    grant.mount_id = uuid::Uuid::new_v4().to_string();
    let other = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    assert!(other.ensure_namespace().await.is_err());
    task.abort();
}

#[tokio::test]
async fn long_link_metadata_uses_private_content_bound_record() {
    let (mut storage, task) = storage().await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let path = RelativePath::new(b"link".as_slice()).unwrap();
    let entry = Entry {
        kind: EntryKind::Symlink {
            target: vec!["component"; 50].join("/").into_bytes(),
        },
        mode: 0o777,
        hardlink: None,
        xattrs: Default::default(),
        modified_ns: None,
    };
    storage
        .apply(&path, None, &entry, &mut std::io::empty())
        .await
        .unwrap();
    assert_eq!(storage.scan().await.unwrap().get(&path), Some(&entry));
    task.abort();
}
