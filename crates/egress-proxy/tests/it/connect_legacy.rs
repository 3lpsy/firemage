use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

#[allow(dead_code)]
use crate::common::websocket as support;

#[tokio::test]
async fn legacy_connect_uses_explicit_authority_without_weakening_host_validation() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let port = reserve_port();
    let mut policy = support::policy(port, 443);
    policy.http.as_mut().unwrap().rules[0].scheme = firemage_egress_policy::SchemeMatch::Https;
    manager
        .register(
            "legacy-client",
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            policy,
            Arc::new(support::Secrets),
        )
        .await
        .unwrap();
    for (request, allowed) in [
        ("CONNECT localhost:443 HTTP/1.0\r\n\r\n", true),
        (
            "CONNECT localhost:443 HTTP/1.0\r\nHost: localhost:443\r\n\r\n",
            true,
        ),
        ("CONNECT localhost:443 HTTP/1.1\r\n\r\n", false),
        (
            "CONNECT localhost:443 HTTP/1.0\r\nHost: other.example:443\r\n\r\n",
            false,
        ),
        (
            "CONNECT localhost:443 HTTP/1.0\r\nHost: localhost:443\r\nHost: localhost:443\r\n\r\n",
            false,
        ),
        ("CONNECT localhost:443 HTTP/1.0\r\nHost: \r\n\r\n", false),
        ("CONNECT other.example:443 HTTP/1.0\r\n\r\n", false),
        ("CONNECT localhost:80 HTTP/1.0\r\n\r\n", false),
        ("CONNECT localhost HTTP/1.0\r\n\r\n", false),
        ("CONNECT localhost:0 HTTP/1.0\r\n\r\n", false),
        ("CONNECT localhost:65536 HTTP/1.0\r\n\r\n", false),
        ("CONNECT user@localhost:443 HTTP/1.0\r\n\r\n", false),
        ("CONNECT http://localhost:443/ HTTP/1.0\r\n\r\n", false),
        (
            "CONNECT localhost:443 HTTP/1.0\r\nContent-Length: 1\r\n\r\nx",
            false,
        ),
        ("GET http://localhost:443/ HTTP/1.0\r\n\r\n", false),
    ] {
        let mut stream = support::connect(port).await;
        stream.write_all(request.as_bytes()).await.unwrap();
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            support::headers(&mut stream),
        )
        .await
        .unwrap();
        let status = response.split_whitespace().nth(1).unwrap();
        if allowed {
            assert_eq!(status, "200", "{request:?}: {response}");
        } else {
            assert!(matches!(status, "400" | "403"), "{request:?}: {response}");
        }
    }
    manager.unregister("legacy-client").await;
}
