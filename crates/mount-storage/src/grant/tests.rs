use super::*;
pub(super) fn grant() -> StorageGrant {
    StorageGrant {
        include: firemage_mount_types::default_include_patterns(),
        mount_id: uuid::Uuid::new_v4().to_string(),
        epoch: 1,
        backend: S3Backend::Garage,
        endpoint: "https://storage.example".into(),
        region: "garage".into(),
        bucket: "files".into(),
        prefix: "shared".into(),
        provider: ProviderSource::StoredAws {
            access_key_secret: "key".into(),
            secret_key_secret: "secret".into(),
            session_token_secret: None,
        },
        limits: Limits::default(),
        ignore: Vec::new(),
        allow_private: false,
        allow_http: false,
        allow_uncoordinated_writes: false,
    }
}
#[test]
fn object_paths_preserve_encoded_characters() {
    let grant = grant();
    grant.ensure_valid().unwrap();
    let key = grant
        .key(&RelativePath::new("space %/é".as_bytes()).unwrap())
        .unwrap();
    assert_eq!(
        grant.url(&key).unwrap().as_str(),
        "https://storage.example/files/shared/space%20%25/%C3%A9"
    );
    assert!(
        grant
            .key(&RelativePath::new(b".firemage-mount/secret".as_slice()).unwrap())
            .is_err()
    );
    assert!(grant.url("shared-elsewhere/file").is_err());
}
