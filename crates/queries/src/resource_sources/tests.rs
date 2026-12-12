use crate::*;
use firemage_wire::{OutboundConnection, OutboundRoute, RemoteResourceSource, ResourceSourceKind};

#[tokio::test]
async fn source_revision_and_proxy_owner_guard_catalog_publication_and_deletion() {
    let db = connect("sqlite::memory:").await.unwrap();
    let owner = add_user(&db, "source-owner".into(), None, true, None)
        .await
        .unwrap();
    let other = add_user(&db, "other-owner".into(), None, true, None)
        .await
        .unwrap();
    let proxy = insert_upstream_proxy(
        &db,
        &owner.id,
        &serde_json::from_value(serde_json::json!({
            "alias":"download", "proxy":{"url":"http://proxy.example:3128","dns":"server"}
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    let source = RemoteResourceSource {
        auth: Default::default(),
        git: None,
        resolved_commit: None,
        url: "https://download.example/file?token=private".into(),
        sha256: Some("a".repeat(64)),
        connection: OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: proxy.id.clone(),
            },
            dns: None,
        },
    };
    let id = uuid::Uuid::new_v4().to_string();
    let row = firemage_orm::file_assets::Model {
        id: id.clone(),
        owner_id: owner.id.clone(),
        alias: "source-file".into(),
        filename: "file".into(),
        storage_name: None,
        size_bytes: 1,
        sha256: "a".repeat(64),
        created_at: now(),
        updated_at: now(),
    };
    let mut cross_owner = row.clone();
    cross_owner.owner_id = other.id;
    assert!(
        insert_file_asset_with_source(&db, cross_owner, Some(&source), None)
            .await
            .is_err()
    );
    insert_file_asset_with_source(&db, row, Some(&source), None)
        .await
        .unwrap();
    let previous = resource_source(&db, ResourceSourceKind::FileAsset, &id)
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{previous:?}").contains("token=private"));
    assert!(
        delete_upstream_proxy(&db, &owner.id, &proxy.id)
            .await
            .is_err()
    );
    let changed = RemoteResourceSource {
        connection: OutboundConnection::direct(),
        ..source
    };
    replace_resource_source(
        &db,
        ResourceSourceKind::FileAsset,
        &id,
        &owner.id,
        Some(&previous),
        Some(&changed),
        None,
    )
    .await
    .unwrap();
    assert!(
        replace_resource_source(
            &db,
            ResourceSourceKind::FileAsset,
            &id,
            &owner.id,
            Some(&previous),
            None,
            None,
        )
        .await
        .is_err()
    );
    let current = resource_source(&db, ResourceSourceKind::FileAsset, &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.revision, previous.revision + 1);
    assert_eq!(current.incarnation, previous.incarnation);
    replace_file_asset(
        &db,
        &owner.id,
        &id,
        ReplacedContent {
            is_active: None,
            host_keys: None,
            authorization: None,
            filename: None,
            storage_name: "uploaded",
            size_bytes: 2,
            sha256: &"b".repeat(64),
            updated_at: now(),
            source: None,
            expected_source: Some(&current),
        },
    )
    .await
    .unwrap();
    assert!(
        resource_source(&db, ResourceSourceKind::FileAsset, &id)
            .await
            .unwrap()
            .is_none()
    );
    delete_upstream_proxy(&db, &owner.id, &proxy.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn publication_rechecks_proxy_revision_under_catalog_transaction() {
    let db = connect("sqlite::memory:").await.unwrap();
    let owner = add_user(&db, "publisher".into(), None, true, None)
        .await
        .unwrap();
    let input: firemage_wire::UpstreamProxyInput = serde_json::from_value(serde_json::json!({
        "alias":"download", "proxy":{"url":"http://proxy.example:3128","dns":"server"}
    }))
    .unwrap();
    let proxy = insert_upstream_proxy(&db, &owner.id, &input).await.unwrap();
    let authorization = ResourceAuthorization {
        owner: owner.id.clone(),
        refresh_generation: 0,
        is_local: false,
        expires_at: None,
        proxy: Some(proxy.clone()),
        proxy_dependencies: Vec::new(),
        secrets: Vec::new(),
        providers: Vec::new(),
    };
    let source = RemoteResourceSource {
        auth: Default::default(),
        git: None,
        resolved_commit: None,
        url: "https://download.example/kernel".into(),
        sha256: None,
        connection: OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: proxy.id.clone(),
            },
            dns: None,
        },
    };
    update_upstream_proxy(
        &db,
        &owner.id,
        &proxy.id,
        &firemage_wire::UpstreamProxyUpdate { revision: 1, input },
    )
    .await
    .unwrap();
    assert!(
        register_kernel_source(
            &db,
            &owner.id,
            "kernel",
            "kernel",
            None,
            Some(&source),
            Some(&authorization)
        )
        .await
        .is_err()
    );
    assert!(
        resource_source(&db, ResourceSourceKind::Kernel, "kernel")
            .await
            .unwrap()
            .is_none()
    );
    assert!(kernel_aliases(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn refresh_between_transfer_check_and_publication_rejects_alias_and_source() {
    let db = connect("sqlite::memory:").await.unwrap();
    let owner = add_user(&db, "refresh-owner".into(), None, true, None)
        .await
        .unwrap();
    put_secret(&db, &owner.id, "token", "sealed".into())
        .await
        .unwrap();
    let mut authorization = ResourceAuthorization {
        owner: owner.id.clone(),
        refresh_generation: 0,
        is_local: false,
        expires_at: None,
        proxy: None,
        proxy_dependencies: Vec::new(),
        secrets: Vec::new(),
        providers: Vec::new(),
    };
    let source = RemoteResourceSource {
        auth: Default::default(),
        git: None,
        resolved_commit: None,
        url: "https://download.example/kernel".into(),
        sha256: None,
        connection: OutboundConnection::direct(),
    };
    authorization.ensure_current(&db).await.unwrap();
    assert_eq!(
        refresh_secret_generation(&db, &owner.id, "token", false)
            .await
            .unwrap(),
        1
    );
    let error = register_kernel_source(
        &db,
        &owner.id,
        "kernel",
        "kernel",
        None,
        Some(&source),
        Some(&authorization),
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("refreshed before publication"),
        "{error:#}"
    );
    assert!(kernel_aliases(&db).await.unwrap().is_empty());
    assert!(
        resource_source(&db, ResourceSourceKind::Kernel, "kernel")
            .await
            .unwrap()
            .is_none()
    );
    authorization.refresh_generation = 1;
    register_kernel_source(
        &db,
        &owner.id,
        "kernel",
        "kernel",
        None,
        Some(&source),
        Some(&authorization),
    )
    .await
    .unwrap();
    assert_eq!(kernel_aliases(&db).await.unwrap().len(), 1);
    assert!(
        refresh_secret_generation(&db, &owner.id, "missing", false)
            .await
            .is_err()
    );
    assert_eq!(secret_refresh_generation(&db, &owner.id).await.unwrap(), 1);
}

#[tokio::test]
async fn publication_writer_reservation_blocks_concurrent_refresh() {
    use sea_orm::TransactionTrait;
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite:{}?mode=rwc",
        directory.path().join("refresh.sqlite").display()
    );
    let db = connect(&url).await.unwrap();
    let other_connection = connect(&url).await.unwrap();
    let owner = add_user(&db, "serialized-refresh".into(), None, true, None)
        .await
        .unwrap();
    put_secret(&db, &owner.id, "token", "sealed".into())
        .await
        .unwrap();
    let tx = db.begin().await.unwrap();
    reserve_secret_graph(&tx, &owner.id).await.unwrap();
    let (entered, started) = tokio::sync::oneshot::channel();
    let mut refresh = {
        let db = other_connection;
        let owner = owner.id.clone();
        tokio::spawn(async move {
            entered.send(()).unwrap();
            refresh_secret_generation(&db, &owner, "token", false).await
        })
    };
    started.await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut refresh)
            .await
            .is_err()
    );
    assert_eq!(secret_refresh_generation(&tx, &owner.id).await.unwrap(), 0);
    tx.commit().await.unwrap();
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), refresh)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        1
    );
}
