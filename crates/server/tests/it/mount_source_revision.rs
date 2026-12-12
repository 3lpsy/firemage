use serde_json::json;
use tokio_tungstenite::tungstenite::{Error, client::IntoClientRequest};

#[tokio::test]
async fn stale_and_legacy_sources_are_rejected_before_acquiring_a_lease() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    firemage_queries::insert_credential(
        &db,
        &owner.id,
        firemage_auth::token_hash("test-token"),
        "session",
        "test",
        firemage_queries::now() + 600,
    )
    .await
    .unwrap();
    let definition = serde_json::from_value(json!({
        "name":"source", "source":{"kind":"remote", "endpoint_id":"directory"}
    }))
    .unwrap();
    let mount = firemage_queries::insert_mount(&db, &owner.id, &definition, "directory")
        .await
        .unwrap();
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            mount_policy: Some(firemage_config::MountHostPolicy {
                allow_remote: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for (query, status, expected) in [
        ("", 400, "upgrade the connecting Firemage client"),
        ("&revision=0", 409, "mount definition changed"),
        ("&revision=2", 409, "mount definition changed"),
    ] {
        let mut request = format!(
            "ws://{address}/v1/mounts/{}/source?identity=directory{query}",
            mount.id
        )
        .into_client_request()
        .unwrap();
        request
            .headers_mut()
            .insert("authorization", "Bearer test-token".parse().unwrap());
        let error = tokio_tungstenite::connect_async(request).await.unwrap_err();
        let Error::Http(response) = error else {
            panic!("{error}")
        };
        assert_eq!(response.status(), status);
        let body = String::from_utf8(response.into_body().unwrap()).unwrap();
        assert!(body.contains(expected), "{body}");
        assert!(!directory.path().join("mount-leases").exists());
        assert!(!directory.path().join("mount-state").exists());
    }
    server.abort();
}
