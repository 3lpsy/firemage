use super::*;

#[tokio::test]
async fn exceptions_select_artifact_without_reading_hidden_objects_or_removing_their_parent() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.ignore = vec!["ios/build".into(), "!ios/build/device-testing.zip".into()];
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
    observer.insert_raw("shared/ios/build/", b"").await;
    observer
        .insert_raw("shared/ios/build/device-testing.zip", b"zip")
        .await;
    observer
        .insert_raw("shared/ios/build/large", &[0; 1024])
        .await;
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    let path = |name: &str| RelativePath::new(name.as_bytes()).unwrap();
    assert_eq!(manifest.len(), 3);
    assert!(manifest.contains_key(&path("ios/build/device-testing.zip")));
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 2);
    let parent = path("ios/build");
    let error = storage
        .remove(&parent, &manifest[&parent])
        .await
        .unwrap_err();
    let error = crate::endpoint::error(error);
    assert_eq!(
        firemage_mount_sync::endpoint_error_kind(&error),
        Some(firemage_mount_sync::EndpointErrorKind::DirectoryNotEmpty),
        "{error:?}"
    );
    assert!(
        storage
            .remove(&path("ios/build/large"), &file(b"zip"))
            .await
            .is_err()
    );
    assert!(
        observer
            .keys()
            .await
            .contains(&"shared/ios/build/large".into())
    );
    task.abort();
}

#[tokio::test]
async fn broad_exception_cannot_restore_private_object_metadata() {
    let (endpoint, task, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint).await;
    let mut grant = template.grant().clone();
    grant.ignore = vec!["**".into(), "!**".into()];
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    observer
        .insert_raw("shared/.firemage-mount/private", &[0; 1024])
        .await;
    observer
        .insert_raw("shared/.firemage-stage-private/file", &[0; 1024])
        .await;
    observer.insert_raw("shared/visible", b"ok").await;
    let before = observer.counts().await;
    let manifest = storage.scan().await.unwrap();
    assert_eq!(manifest.len(), 1);
    assert_eq!(observer.counts().await.body_gets - before.body_gets, 1);
    assert!(manifest.contains_key(&RelativePath::new(b"visible".as_slice()).unwrap()));
    task.abort();
}
