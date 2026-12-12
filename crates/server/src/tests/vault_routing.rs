use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn headers(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        anyhow::ensure!(bytes.len() < 16384, "headers too large");
        bytes.push(stream.read_u8().await?);
    }
    Ok(String::from_utf8(bytes)?)
}

#[tokio::test]
async fn vault_kv_uses_selected_tls_proxy_and_isolates_roots_headers_and_redirects() {
    let (destination_ca, destination_tls) = crate::tests::oidc_tls::certificate(11);
    let (proxy_ca, proxy_tls) = crate::tests::oidc_tls::certificate(12);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::<String>::new()));
    let response = Arc::new(Mutex::new((
        200,
        serde_json::json!({
            "data":{"data":{"value":"line one\nline two\n"},"metadata":{"version":7}}
        })
        .to_string(),
    )));
    let reads = received.clone();
    let reply = response.clone();
    let provider_task = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = destination_tls.clone();
            let reads = reads.clone();
            let reply = reply.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = tls.accept(stream).await else {
                    return;
                };
                let Ok(request) = headers(&mut stream).await else {
                    return;
                };
                reads.lock().unwrap().push(request);
                let (status, body) = reply.lock().unwrap().clone();
                let response = format!(
                    "HTTP/1.1 {status} Result\r\nContent-Length: {}\r\nLocation: https://127.0.0.1:1/token-must-not-leak\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = listener.local_addr().unwrap();
    let proxy_requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let connects = proxy_requests.clone();
    let proxy_task = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = proxy_tls.clone();
            let connects = connects.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = tls.accept(stream).await else {
                    return;
                };
                let Ok(request) = headers(&mut stream).await else {
                    return;
                };
                connects.lock().unwrap().push(request);
                let mut upstream = tokio::net::TcpStream::connect(destination).await.unwrap();
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
            });
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "vault-test".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let runtime = firemage_runtime::Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().to_owned()),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            ..Default::default()
        },
    );
    let secrets = runtime.secrets().await.unwrap();
    secrets.put(&owner, "token", "fixture-token").await.unwrap();
    secrets
        .put(&owner, "destination-ca", &destination_ca)
        .await
        .unwrap();
    secrets.put(&owner, "proxy-ca", &proxy_ca).await.unwrap();
    let input = serde_json::from_value(serde_json::json!({
        "alias":"vault-proxy", "ca_secret":"proxy-ca",
        "proxy":{"url":format!("https://{proxy_address}"), "dns":"server"}
    }))
    .unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&db, &owner, &input)
        .await
        .unwrap();
    let input = serde_json::from_value(serde_json::json!({"name":"vault", "source":{
        "kind":"vault-kv", "address":format!("https://{destination}"), "token_secret":"token",
        "namespace":"team/services", "ca_secret":"destination-ca", "cache_ttl_seconds":0,
        "connection":{"route":{"mode":"proxy", "proxy":proxy.id}}
    }}))
    .unwrap();
    let provider = firemage_queries::insert_credential_provider(&db, &owner, &input)
        .await
        .unwrap();
    let mut input = firemage_wire::SecretSourceUpdate {
        revision: None,
        source: firemage_wire::VaultKvSource {
            provider: provider.id,
            engine: firemage_wire::VaultKvEngine::V2,
            mount: "kv".into(),
            path: "app config/key".into(),
            field: "value".into(),
            version: Some(7),
        },
    };
    secrets.put_source(&owner, "remote", &input).await.unwrap();
    assert!(received.lock().unwrap().is_empty());
    assert_eq!(
        secrets.resolve(&owner, "remote").await.unwrap().expose(),
        "line one\nline two\n"
    );
    let request = received.lock().unwrap()[0].to_ascii_lowercase();
    assert!(request.starts_with("get /v1/kv/data/app%20config/key?version=7 http/1.1\r\n"));
    assert!(request.contains("x-vault-token: fixture-token\r\n"));
    assert!(request.contains("x-vault-namespace: team/services\r\n"));
    assert!(!request.contains("proxy-authorization"));
    let request = proxy_requests.lock().unwrap()[0].to_ascii_lowercase();
    assert!(request.starts_with(&format!("connect {destination} http/1.1\r\n")));
    assert!(!request.contains("fixture-token"));
    for (status, body) in [
        (403, "private diagnostic"),
        (404, "private diagnostic"),
        (302, "private diagnostic"),
        (
            200,
            r#"{"data":{"data":{"value":12},"metadata":{"version":7}}}"#,
        ),
        (
            200,
            r#"{"data":{"data":{"value":"wrong"},"metadata":{"version":6}}}"#,
        ),
        (
            200,
            r#"{"data":{"data":{"value":"deleted"},"metadata":{"version":7,"destroyed":true}}}"#,
        ),
        (
            200,
            r#"{"data":{"data":{"value":"deleted"},"metadata":{"version":7,"deletion_time":"2026-01-01T00:00:00Z"}}}"#,
        ),
    ] {
        *response.lock().unwrap() = (status, body.into());
        let error = secrets
            .resolve(&owner, "remote")
            .await
            .unwrap_err()
            .to_string();
        assert!(!error.contains("private diagnostic"));
        assert!(!error.contains("fixture-token"));
    }
    *response.lock().unwrap() = (
        200,
        serde_json::json!({
            "data":{"data":{"value":"oversized"},"metadata":{"version":7}},
            "padding":"x".repeat(131073)
        })
        .to_string(),
    );
    let oversized = secrets.resolve(&owner, "remote").await.unwrap_err();
    assert_eq!(oversized.to_string(), "outbound request failed");
    assert_eq!(received.lock().unwrap().len(), 9);
    input.revision = Some(1);
    input.source.engine = firemage_wire::VaultKvEngine::V1;
    input.source.version = None;
    secrets.put_source(&owner, "remote", &input).await.unwrap();
    *response.lock().unwrap() = (200, r#"{"data":{"value":"kv-one"}}"#.into());
    assert_eq!(
        secrets.resolve(&owner, "remote").await.unwrap().expose(),
        "kv-one"
    );
    assert!(
        received
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .starts_with("GET /v1/kv/app%20config/key HTTP/1.1")
    );
    secrets
        .put(&owner, "destination-ca", &proxy_ca)
        .await
        .unwrap();
    assert!(secrets.resolve(&owner, "remote").await.is_err());
    secrets
        .put(&owner, "destination-ca", &destination_ca)
        .await
        .unwrap();
    secrets
        .put(&owner, "proxy-ca", &destination_ca)
        .await
        .unwrap();
    assert!(secrets.resolve(&owner, "remote").await.is_err());
    secrets.put(&owner, "proxy-ca", &proxy_ca).await.unwrap();
    assert_eq!(
        secrets.resolve(&owner, "remote").await.unwrap().expose(),
        "kv-one"
    );
    secrets
        .put(&owner, "oidc-proxy-ca", &proxy_ca)
        .await
        .unwrap();
    let oidc_proxy_input = serde_json::from_value(serde_json::json!({
        "alias":"oidc-proxy", "ca_secret":"oidc-proxy-ca",
        "proxy":{"url":format!("https://{proxy_address}"), "dns":"server",
            "username":"oidc", "password":{"secret":"remote"}}
    }))
    .unwrap();
    let oidc_proxy = firemage_queries::insert_upstream_proxy(&db, &owner, &oidc_proxy_input)
        .await
        .unwrap();
    let oidc_config = firemage_config::OidcOutbound {
        owner: Some(owner.clone()),
        connection: firemage_config::OutboundConnection {
            route: firemage_config::OutboundRoute::Proxy {
                proxy: oidc_proxy.id,
            },
            dns: None,
        },
    };
    let route = runtime.oidc_connection(&oidc_config).await.unwrap();
    let request = reqwest::Client::new()
        .get(format!("https://{destination}/discovery"))
        .build()
        .unwrap();
    route.send(request, Some(&destination_ca)).await.unwrap();
    route.ensure_authorized().await.unwrap();
    secrets
        .put(&owner, "oidc-proxy-ca", &destination_ca)
        .await
        .unwrap();
    assert!(route.ensure_authorized().await.is_err());
    let changed = runtime.oidc_connection(&oidc_config).await.unwrap();
    let request = || {
        reqwest::Client::new()
            .get(format!("https://{destination}/discovery"))
            .build()
            .unwrap()
    };
    let discovery_requests = || {
        received
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.starts_with("GET /discovery HTTP/1.1\r\n"))
            .count()
    };
    let before = discovery_requests();
    assert!(
        changed
            .send(request(), Some(&destination_ca))
            .await
            .is_err()
    );
    assert_eq!(discovery_requests(), before);
    secrets
        .put(&owner, "oidc-proxy-ca", &proxy_ca)
        .await
        .unwrap();
    let route = runtime.oidc_connection(&oidc_config).await.unwrap();
    route.send(request(), Some(&destination_ca)).await.unwrap();
    secrets
        .put(&owner, "token", "rotated-bootstrap-token")
        .await
        .unwrap();
    assert!(route.ensure_authorized().await.is_err());
    proxy_task.abort();
    provider_task.abort();
}
