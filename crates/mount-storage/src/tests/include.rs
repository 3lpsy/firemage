use super::*;

#[tokio::test]
async fn inclusion_skips_unselected_content_and_denies_direct_object_operations() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.include = vec!["visible".into(), "excluded".into()];
    grant.ignore = vec!["excluded".into()];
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
    observer.insert_raw("shared/hidden", &[0; 1024]).await;
    observer.insert_raw("shared/excluded", &[1; 1024]).await;
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    assert_eq!(manifest.len(), 1);
    assert!(manifest.contains_key(&RelativePath::new(b"visible".as_slice()).unwrap()));
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 1);
    for name in ["hidden", "excluded"] {
        let path = RelativePath::new(name.as_bytes()).unwrap();
        assert!(
            storage
                .read(&path, &file(b"ok"), &mut Vec::new())
                .await
                .is_err()
        );
        assert!(
            storage
                .apply(&path, None, &file(b"ok"), &mut b"ok".as_slice())
                .await
                .is_err()
        );
        assert!(storage.remove(&path, &file(b"ok")).await.is_err());
    }
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 1);
    assert!(observer.keys().await.contains(&"shared/hidden".into()));
    assert!(observer.keys().await.contains(&"shared/excluded".into()));
    task.abort();
}

#[tokio::test]
async fn metadata_collection_preserves_unselected_file_metadata_until_reincluded() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let mut storage = storage_at(endpoint).await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let visible = RelativePath::new(b"visible".as_slice()).unwrap();
    let hidden = RelativePath::new(b"hidden".as_slice()).unwrap();
    let extended = |bytes: &[u8], marker: u8| {
        let mut entry = file(bytes);
        entry
            .xattrs
            .insert("user.comment".into(), vec![marker; 4096]);
        entry
    };
    let old = extended(b"old", 1);
    let new = extended(b"new", 2);
    let retained = extended(b"private", 3);
    storage
        .apply(&visible, None, &old, &mut b"old".as_slice())
        .await
        .unwrap();
    storage
        .apply(&visible, Some(&old), &new, &mut b"new".as_slice())
        .await
        .unwrap();
    storage
        .apply(&hidden, None, &retained, &mut b"private".as_slice())
        .await
        .unwrap();
    let mut grant = storage.grant().clone();
    grant.include = vec!["visible".into()];
    let narrowed = S3Storage::new(
        grant.clone(),
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    let before = observer.counts().await;
    assert_eq!(narrowed.collect_metadata().await.unwrap(), 1);
    assert_eq!(observer.counts().await.body_gets, before.body_gets);
    grant.include = vec!["**".into()];
    let reopened = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    let manifest = reopened.scan().await.unwrap();
    assert_eq!(manifest.get(&hidden), Some(&retained));
    assert_eq!(manifest.get(&visible), Some(&new));
    task.abort();
}

#[tokio::test]
async fn implicit_parents_remain_visible_without_exposing_hidden_object_content() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.include = vec!["src/*.rs".into()];
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    observer
        .insert_raw("shared/src/private.txt", b"private")
        .await;
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    let parent = RelativePath::new(b"src".as_slice()).unwrap();
    let entry = manifest
        .get(&parent)
        .expect("existing physical parent must remain represented");
    assert!(matches!(entry.kind, EntryKind::Directory));
    assert_eq!(manifest.len(), 1);
    assert_eq!(observer.counts().await.body_gets, before.body_gets);
    assert!(storage.remove(&parent, entry).await.is_err());
    assert!(
        observer
            .keys()
            .await
            .contains(&"shared/src/private.txt".into())
    );
    task.abort();
}

#[tokio::test]
async fn implicit_parent_directories_obey_manifest_quota() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.include = vec!["*.rs".into()];
    grant.limits.max_entries = 1;
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    observer
        .insert_raw("shared/a/private.txt", b"private")
        .await;
    observer
        .insert_raw("shared/b/private.txt", b"private")
        .await;
    let before = observer.counts().await;
    assert!(storage.scan().await.is_err());
    assert_eq!(observer.counts().await.body_gets, before.body_gets);
    task.abort();
}
