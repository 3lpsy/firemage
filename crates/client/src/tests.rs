use crate::Client;
use axum::{Router, routing::get};

// Identity-provider requests must reach their own host even when Firemage is on a socket.
#[tokio::test]
async fn outbound_http_ignores_the_firemage_socket() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("firemage.sock");
    let firemage = tokio::net::UnixListener::bind(&socket).unwrap();
    let app = Router::new().route("/", get(|| async { "firemage" }));
    tokio::spawn(async move { axum::serve(firemage, app).await });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route("/", get(|| async { "provider" }));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = Client::new("http://firemage", Some(&socket), None).unwrap();
    let body = client
        .outbound_http()
        .get(format!("http://{address}/"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "provider");
}

#[tokio::test]
async fn ipv6_loopback_client_keeps_authority_and_authentication() {
    let listener = tokio::net::TcpListener::bind("[::1]:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/identity",
        get(|headers: axum::http::HeaderMap| async move {
            assert_eq!(headers.get("authorization").unwrap(), "Bearer test-token");
            axum::Json(serde_json::json!({"ok":true}))
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await });
    let client = Client::new(
        &format!("http://{address}"),
        None,
        Some("test-token".into()),
    )
    .unwrap();
    let result: serde_json::Value = client.get("/identity").await.unwrap();
    assert_eq!(result["ok"], true);
    for base in [
        "http://[::]",
        "http://[fd70::1]",
        "http://[::ffff:192.0.2.1]",
    ] {
        assert!(Client::new(base, None, None).is_err());
    }
    assert!(Client::new("http://[::ffff:127.0.0.1]", None, None).is_ok());
    task.abort();
}

#[tokio::test]
async fn third_party_http_does_not_inherit_the_api_proxy() {
    let api_proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = api_proxy.local_addr().unwrap();
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider_address = provider.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            provider,
            Router::new().route("/", get(|| async { "identity-provider" })),
        )
        .await
        .unwrap();
    });
    let policy = firemage_outbound::ClientPolicy {
        proxy: Some(
            serde_json::from_value(
                serde_json::json!({"url":format!("http://{proxy_address}"), "dns":"server"}),
            )
            .unwrap(),
        ),
        ..Default::default()
    };
    let client = Client::with_policy(
        "https://api.example.test",
        None,
        Some("api-token".into()),
        None,
        &policy,
        &firemage_outbound::NoSecrets,
    )
    .await
    .unwrap();
    let response = client
        .outbound_http()
        .get(format!("http://{provider_address}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "identity-provider");
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), api_proxy.accept())
            .await
            .is_err()
    );
    task.abort();
}
