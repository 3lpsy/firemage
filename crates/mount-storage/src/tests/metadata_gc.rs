use super::*;

fn extended(data: &[u8], marker: u8) -> Entry {
    let mut entry = file(data);
    entry
        .xattrs
        .insert("user.comment".into(), vec![marker; 4096]);
    entry
}

#[tokio::test]
async fn collection_preserves_ignored_refs_foreign_namespace_and_pending_uploads() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let mut storage = storage_at(endpoint).await;
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let path = RelativePath::new(b"file".as_slice()).unwrap();
    let ignored = RelativePath::new(b"ignored".as_slice()).unwrap();
    let old = extended(b"old", b'a');
    storage
        .apply(&path, None, &old, &mut b"old".as_slice())
        .await
        .unwrap();
    let current = extended(b"new", b'b');
    storage
        .apply(&path, Some(&old), &current, &mut b"new".as_slice())
        .await
        .unwrap();
    storage
        .apply(
            &ignored,
            None,
            &extended(b"ignored", b'c'),
            &mut b"ignored".as_slice(),
        )
        .await
        .unwrap();
    let mut grant = storage.grant().clone();
    grant.ignore = vec!["ignored".into()];
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    let foreign = format!(
        "shared/.firemage-mount/{}/metadata/{}",
        uuid::Uuid::new_v4(),
        "0".repeat(64)
    );
    observer.insert_raw(&foreign, b"unowned").await;
    let pending = storage
        .grant
        .private_key(&format!("uploads/{}", uuid::Uuid::new_v4()));
    observer.insert_raw(&pending, b"pending").await;
    let before = observer.keys().await;
    assert_eq!(storage.collect_metadata().await.unwrap(), 0);
    assert_eq!(observer.keys().await, before);
    observer.remove_raw(&pending).await;
    let counts = observer.counts().await;
    assert_eq!(storage.collect_metadata().await.unwrap(), 1);
    assert_eq!(
        observer.counts().await.body_gets,
        counts.body_gets,
        "collection only audits metadata headers"
    );
    assert!(observer.keys().await.contains(&foreign));
    let owned = storage.grant.private_key("metadata/");
    assert_eq!(
        observer
            .keys()
            .await
            .iter()
            .filter(|key| key.starts_with(&owned))
            .count(),
        2
    );
    assert_eq!(storage.scan().await.unwrap()[&path], current);

    let orphan = storage
        .grant
        .private_key(&format!("metadata/{}", "1".repeat(64)));
    observer.insert_raw(&orphan, b"orphan").await;
    observer.incomplete_listing(true).await;
    assert!(storage.collect_metadata().await.is_err());
    assert!(observer.keys().await.contains(&orphan));
    observer.incomplete_listing(false).await;
    assert_eq!(storage.collect_metadata().await.unwrap(), 1);
    task.abort();
}

#[tokio::test]
async fn regular_scans_collect_sidecars_created_by_repeated_updates() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.limits.max_entries = 1;
    let mut storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    storage.ensure_namespace().await.unwrap();
    storage.verify_capabilities().await.unwrap();
    let path = RelativePath::new(b"file".as_slice()).unwrap();
    let mut old = None;
    for value in 0..4 {
        let data = [value];
        let entry = extended(&data, value);
        storage
            .apply(&path, old.as_ref(), &entry, &mut data.as_slice())
            .await
            .unwrap();
        assert_eq!(storage.scan().await.unwrap()[&path], entry);
        let prefix = storage.grant.private_key("metadata/");
        assert_eq!(
            observer
                .keys()
                .await
                .iter()
                .filter(|key| key.starts_with(&prefix))
                .count(),
            1
        );
        old = Some(entry);
    }
    task.abort();
}
