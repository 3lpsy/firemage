use super::*;
use crate::cache::POLL_INTERVAL;

fn expire(storage: &S3Storage) {
    if let Some((checked, _)) = &mut storage.cache.lock().unwrap().manifest {
        *checked = std::time::Instant::now() - POLL_INTERVAL;
    }
}

#[tokio::test]
async fn polls_share_listing_and_reuse_hashes_but_refresh_metadata() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let mut storage = storage_at(endpoint).await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    for index in 0..8 {
        let path = RelativePath::new(format!("file-{index}").into_bytes()).unwrap();
        storage
            .apply(&path, None, &file(b"old"), &mut b"old".as_slice())
            .await
            .unwrap();
    }
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    let cold = observer.counts().await;
    assert_eq!(cold.listings - before.listings, 1);
    assert_eq!(cold.body_gets - before.body_gets, 8);
    for _ in 0..4 {
        assert_eq!(storage.poll_scan().await.unwrap(), manifest);
    }
    let shared = observer.counts().await;
    assert_eq!(shared.listings, cold.listings);
    assert_eq!(shared.heads, cold.heads);
    assert_eq!(shared.body_gets, cold.body_gets);
    expire(&storage);
    assert_eq!(storage.poll_scan().await.unwrap(), manifest);
    let warm = observer.counts().await;
    assert_eq!(warm.listings - cold.listings, 1);
    assert_eq!(warm.heads - cold.heads, 8);
    assert_eq!(warm.body_gets, cold.body_gets);

    let path = RelativePath::new(b"file-0".as_slice()).unwrap();
    let mut metadata = manifest[&path].clone();
    metadata.mode = 0o600;
    metadata
        .xattrs
        .insert("user.comment".into(), b"changed metadata".to_vec());
    observer.set_metadata("shared/file-0", &metadata).await;
    // Mutation checks never rely on the still-fresh cached manifest.
    assert!(
        storage
            .apply(
                &path,
                Some(&manifest[&path]),
                &file(b"new"),
                &mut b"new".as_slice()
            )
            .await
            .is_err()
    );
    assert_eq!(storage.scan().await.unwrap()[&path], metadata);
    let after_metadata = observer.counts().await;
    assert_eq!(after_metadata.body_gets, warm.body_gets);

    observer.replace("shared/file-0", b"external").await;
    expire(&storage);
    let current = storage.poll_scan().await.unwrap();
    assert_eq!(current[&path], file(b"external"));
    let changed = observer.counts().await;
    assert_eq!(changed.body_gets - after_metadata.body_gets, 1);
    storage
        .apply(
            &path,
            Some(&current[&path]),
            &file(b"local"),
            &mut b"local".as_slice(),
        )
        .await
        .unwrap();
    let before_scan = observer.counts().await;
    assert_eq!(
        before_scan.listings, changed.listings,
        "replacement must not list the full prefix"
    );
    assert_eq!(storage.poll_scan().await.unwrap()[&path], file(b"local"));
    assert_eq!(observer.counts().await.body_gets - before_scan.body_gets, 1);
    task.abort();
}

#[tokio::test]
async fn implicit_directory_deletion_checks_only_its_prefix() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let mut storage = storage_at(endpoint).await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let child = RelativePath::new(b"directory/child".as_slice()).unwrap();
    let parent = RelativePath::new(b"directory".as_slice()).unwrap();
    storage
        .apply(&child, None, &file(b"data"), &mut b"data".as_slice())
        .await
        .unwrap();
    let directory = storage.scan().await.unwrap()[&parent].clone();
    assert!(storage.remove(&parent, &directory).await.is_err());
    // A directory marker and an implicit parent must describe one directory.
    storage
        .apply(&parent, Some(&directory), &directory, &mut std::io::empty())
        .await
        .unwrap();
    assert_eq!(storage.scan().await.unwrap().len(), 2);
    storage.remove(&child, &file(b"data")).await.unwrap();
    let before = observer.counts().await;
    storage.remove(&parent, &directory).await.unwrap();
    assert_eq!(observer.counts().await.body_gets, before.body_gets);
    assert!(storage.scan().await.unwrap().is_empty());
    storage
        .apply(&child, None, &file(b"data"), &mut b"data".as_slice())
        .await
        .unwrap();
    let implicit = storage.scan().await.unwrap()[&parent].clone();
    storage.remove(&child, &file(b"data")).await.unwrap();
    storage.remove(&parent, &implicit).await.unwrap();
    assert!(storage.scan().await.unwrap().is_empty());
    // Removing a marker must reject a child created after the previous scan.
    storage
        .apply(&parent, None, &directory, &mut std::io::empty())
        .await
        .unwrap();
    storage.scan().await.unwrap();
    storage
        .apply(&child, None, &file(b"data"), &mut b"data".as_slice())
        .await
        .unwrap();
    assert!(storage.remove(&parent, &directory).await.is_err());
    task.abort();
}

#[tokio::test]
async fn cached_scan_still_checks_parent_authorization() {
    struct Authorization(std::sync::atomic::AtomicBool);
    #[async_trait::async_trait]
    impl RequestAuthorizer for Authorization {
        async fn ensure_authorized(&self) -> anyhow::Result<()> {
            anyhow::ensure!(self.0.load(std::sync::atomic::Ordering::Acquire), "revoked");
            Ok(())
        }
    }
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let authorization = Arc::new(Authorization(std::sync::atomic::AtomicBool::new(true)));
    let storage = storage_at(endpoint)
        .await
        .with_authorizer(authorization.clone());
    storage.scan().await.unwrap();
    let before = observer.counts().await;
    authorization
        .0
        .store(false, std::sync::atomic::Ordering::Release);
    assert!(storage.poll_scan().await.is_err());
    assert_eq!(observer.counts().await.listings, before.listings);
    task.abort();
}

#[tokio::test]
async fn ignored_objects_skip_path_validation_quotas_and_content_requests() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.ignore = vec!["vendor/*".into()];
    grant.limits.max_entries = 1;
    grant.limits.max_file_bytes = 4;
    grant.limits.max_total_bytes = 4;
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    observer.insert_raw("shared/visible", b"ok").await;
    observer.insert_raw("shared/vendor/large", &[0; 1024]).await;
    observer.insert_raw("shared/vendor/bad//name", b"bad").await;
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    assert_eq!(manifest.len(), 1);
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 1);
    assert_eq!(observer.counts().await.heads - before.heads, 1);
    let ignored = RelativePath::new(b"vendor/large".as_slice()).unwrap();
    assert!(
        storage
            .read(&ignored, &file(b"ok"), &mut Vec::new())
            .await
            .is_err()
    );
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 1);
    task.abort();
}
