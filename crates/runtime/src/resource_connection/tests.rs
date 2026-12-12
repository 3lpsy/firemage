use firemage_wire::OutboundConnection;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[tokio::test]
async fn direct_resources_require_locked_engine_authority_and_transfer_over_http() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::ensure_direct_owner(&db).await.unwrap();
    let mut runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            ..Default::default()
        },
    );
    let route = OutboundConnection::direct();
    assert!(
        runtime
            .resource_client(&owner.id, &route, None, &[])
            .await
            .is_err()
    );
    let lock = firemage_runtime_host::DataDirectoryLock::new(
        std::fs::File::create(directory.path().join("server.lock")).unwrap(),
    );
    lock.file().try_lock().unwrap();
    runtime.secrets().await.unwrap();
    runtime
        .authorize_locked_resource_owner(&owner.id, &lock)
        .await
        .unwrap();
    let client = runtime
        .resource_client(&owner.id, &route, None, &[])
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/resource", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        assert!(request.starts_with(b"GET /resource HTTP/1.1\r\n"));
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
    });
    let response = client
        .execute(reqwest::Request::new(
            reqwest::Method::GET,
            url.parse().unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(response.url().as_str(), url);
    assert_eq!(response.text().await.unwrap(), "ok");
    server.await.unwrap();
    client.ensure_authorized().await.unwrap();

    let user = firemage_queries::add_user(
        &runtime.db,
        "disabled-resource-owner".into(),
        None,
        false,
        None,
    )
    .await
    .unwrap();
    use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
    let mut disabled = user.clone().into_active_model();
    disabled.disabled = Set(true);
    disabled.update(&runtime.db).await.unwrap();
    assert!(
        runtime
            .resource_client(&user.id, &route, None, &[])
            .await
            .is_err()
    );
    assert!(
        runtime
            .authorize_locked_resource_owner(&user.id, &lock)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn shared_kernel_bytes_do_not_expose_importers_source_authority() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "importer".into(), None, true, None)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&db, "consumer".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            kernel_dir: Some(directory.path().join("kernels")),
            ..Default::default()
        },
    );
    runtime
        .upload_kernel("test-kernel", "kernel", vec![1, 2, 3])
        .await
        .unwrap();
    let source = firemage_wire::RemoteResourceSource {
        auth: Default::default(),
        git: None,
        resolved_commit: None,
        url: "https://download.example/kernel?token=private".into(),
        sha256: None,
        connection: OutboundConnection::direct(),
    };
    firemage_queries::register_kernel_source(
        &runtime.db,
        &owner.id,
        "test-kernel",
        "kernel",
        None,
        Some(&source),
        None,
    )
    .await
    .unwrap();
    assert!(runtime.kernel("test-kernel").await.is_ok());
    let view = runtime
        .resource_source_view(
            &owner.id,
            firemage_wire::ResourceSourceKind::Kernel,
            "test-kernel",
        )
        .await
        .unwrap()
        .unwrap();
    assert!(!view.url.contains("private"));
    assert_eq!(view.effective_dns, firemage_wire::DestinationDns::Server);
    assert!(
        runtime
            .resource_source_view(
                &other.id,
                firemage_wire::ResourceSourceKind::Kernel,
                "test-kernel"
            )
            .await
            .is_err()
    );
}
