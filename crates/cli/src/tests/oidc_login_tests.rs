#[path = "oidc_fixture.rs"]
mod fixture;
use fixture::Server;
use serde_json::json;

#[tokio::test]
async fn device_authorization_and_polling_use_oidc_route_separately_from_api() {
    let provider = Server::http(true, |request, number| {
        assert!(!request.to_ascii_lowercase().contains("proxy-authorization:"));
        if request.starts_with("POST /device ") {
            assert!(request.contains("client_id=cli-fixture"));
            json!({"verification_uri":"https://login.example/activate", "user_code":"ABCD", "device_code":"device-token", "interval":1, "expires_in":20})
        } else {
            assert!(request.starts_with("POST /token "));
            assert!(request.contains("device_code=device-token"));
            if number % 3 == 1 { json!({"error":"authorization_pending"}) }
            else { json!({"id_token":"issued-id-token"}) }
        }
    }).await;
    let issuer = format!("https://{}", provider.address);
    let api = Server::http(false, move |request, _| {
        if request.starts_with("GET /v1/auth/oidc ") {
            json!({"client_id":"cli-fixture", "device_authorization_endpoint":format!("{issuer}/device"), "token_endpoint":format!("{issuer}/token")})
        } else {
            assert!(request.starts_with("POST /v1/auth/oidc "));
            assert!(request.contains("issued-id-token"));
            json!({"token":"api-session", "expires_at":2000000000})
        }
    }).await;
    let proxy = Server::proxy(provider.address).await;
    let directory = tempfile::tempdir().unwrap();
    let ca = directory.path().join("provider.pem");
    std::fs::write(&ca, provider.ca.as_ref().unwrap()).unwrap();
    let mut settings = firemage_config::Client {
        url: Some(format!("http://{}", api.address)),
        client_oidc: Some(firemage_config::ClientOidc {
            proxy: None,
            ca_cert: Some(ca.clone()),
        }),
        ..Default::default()
    };
    for proxied in [false, true] {
        settings.client_oidc.as_mut().unwrap().proxy = proxied.then(|| {
            serde_json::from_value(
                json!({"url":format!("http://{}", proxy.address), "dns":"server"}),
            )
            .unwrap()
        });
        let client = crate::client_transport::client(&settings, None)
            .await
            .unwrap();
        let token = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            super::login(&client, &settings),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(token.token, "api-session");
        assert_eq!(
            proxy.requests.lock().await.len(),
            if proxied { 3 } else { 0 }
        );
    }
    assert_eq!(provider.requests.lock().await.len(), 6);
    assert_eq!(api.requests.lock().await.len(), 4);

    let dead_proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unavailable = dead_proxy.local_addr().unwrap();
    drop(dead_proxy);
    settings.client_oidc.as_mut().unwrap().proxy =
        Some(serde_json::from_value(json!({"url":format!("http://{unavailable}")})).unwrap());
    let client = crate::client_transport::client(&settings, None)
        .await
        .unwrap();
    assert!(super::login(&client, &settings).await.is_err());
    assert_eq!(provider.requests.lock().await.len(), 6);
    assert_eq!(api.requests.lock().await.len(), 5);
    settings.client_oidc.as_mut().unwrap().proxy = None;
    settings.client_oidc.as_mut().unwrap().ca_cert = None;
    assert!(super::login(&client, &settings).await.is_err());
    assert_eq!(provider.requests.lock().await.len(), 6);
}
