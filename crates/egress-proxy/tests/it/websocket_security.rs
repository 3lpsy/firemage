#[allow(dead_code)]
use crate::common::websocket as support;
use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use support::*;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn invalid_upstream_upgrade_and_unsolicited_101_never_reach_guest() {
    for (case, (response, upgrade)) in [
        (
            String::from_utf8(RESPONSE.to_vec())
                .unwrap()
                .replace("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=", "incorrect"),
            true,
        ),
        (
            String::from_utf8(RESPONSE.to_vec())
                .unwrap()
                .replace("\r\n\r\n", "\r\nSec-WebSocket-Protocol: unoffered\r\n\r\n"),
            true,
        ),
        (String::from_utf8(RESPONSE.to_vec()).unwrap(), false),
        (format!("\r\n\r\nHTTP/1.1 101 {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n", "x".repeat(33000)), true),
        (
            String::from_utf8(RESPONSE.to_vec()).unwrap().replace(
                "\r\n\r\n",
                &format!("\r\nX-Large: {}\r\n\r\n", "x".repeat(33000)),
            ),
            true,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            headers(&mut stream).await;
            let _ = stream.write_all(response.as_bytes()).await;
        });
        let directory = tempfile::tempdir().unwrap();
        let recorder = Arc::new(Recorder::default());
        let manager = EgressManager::new_with_sink(directory.path(), recorder.clone())
            .await
            .unwrap();
        let listen = reserve_port();
        manager
            .register(
                "vm",
                Ipv4Addr::new(127, 0, 0, 2),
                Ipv4Addr::LOCALHOST,
                policy(listen, origin),
                Arc::new(Secrets),
            )
            .await
            .unwrap();
        let mut stream = connect(listen).await;
        let request = if upgrade {
            request(origin)
        } else {
            format!("GET http://localhost:{origin}/ HTTP/1.1\r\nHost: localhost:{origin}\r\n\r\n")
        };
        stream.write_all(request.as_bytes()).await.unwrap();
        let result = headers(&mut stream).await;
        assert!(
            result.starts_with("HTTP/1.1 403"),
            "case {case}: {}",
            result.lines().next().unwrap_or_default()
        );
        task.await.unwrap();
        manager.unregister("vm").await;
        let events = recorder.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert!(
            events[0]
                .detail
                .as_ref()
                .unwrap()
                .get("websocket")
                .is_none()
        );
    }
}
struct PendingSecrets;
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for PendingSecrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        std::future::pending().await
    }
}
#[tokio::test]
async fn handshake_budget_includes_secret_resolution_and_revocation_interrupts_it() {
    for cancel in [false, true] {
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = target.local_addr().unwrap().port();
        let directory = tempfile::tempdir().unwrap();
        let manager = EgressManager::new(directory.path()).await.unwrap();
        let listen = reserve_port();
        let mut policy = policy(listen, origin);
        let rule = &mut policy.http.as_mut().unwrap().rules[0];
        rule.timeout_secs = Some(1);
        rule.scheme = firemage_egress_policy::SchemeMatch::Http;
        rule.headers.insert(
            "authorization".into(),
            firemage_egress_policy::ValueSource::Secret {
                secret: "pending".into(),
                prefix: String::new(),
            },
        );
        manager
            .register(
                "vm",
                Ipv4Addr::new(127, 0, 0, 2),
                Ipv4Addr::LOCALHOST,
                policy,
                Arc::new(PendingSecrets),
            )
            .await
            .unwrap();
        let mut stream = connect(listen).await;
        stream.write_all(request(origin).as_bytes()).await.unwrap();
        if cancel {
            tokio::time::sleep(Duration::from_millis(30)).await;
            tokio::time::timeout(Duration::from_millis(300), manager.unregister("vm"))
                .await
                .unwrap();
        } else {
            assert!(
                tokio::time::timeout(Duration::from_secs(2), headers(&mut stream))
                    .await
                    .unwrap()
                    .starts_with("HTTP/1.1 504")
            );
            manager.unregister("vm").await;
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(30), target.accept())
                .await
                .is_err()
        );
    }
}
#[tokio::test]
async fn failed_proxy_and_private_destination_never_fall_back() {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = target.local_addr().unwrap().port();
    for proxied in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let manager = EgressManager::new(directory.path()).await.unwrap();
        let listen = reserve_port();
        let mut policy = policy(listen, origin);
        let rule = &mut policy.http.as_mut().unwrap().rules[0];
        if proxied {
            rule.upstream = Some(firemage_egress_policy::UpstreamRoute::Inline {
                proxy: firemage_egress_policy::UpstreamProxy {
                    ca_secret: None,
                    udp: None,
                    delegated_dns_hosts: Default::default(),
                    dns: firemage_egress_policy::DestinationDns::Proxy,
                    url: format!("http://127.0.0.1:{}", reserve_port()),
                    username: None,
                    password: None,
                    ca_pem: None,
                },
            });
        } else {
            rule.allowed_ips.clear();
        }
        manager
            .register(
                "vm",
                Ipv4Addr::new(127, 0, 0, 2),
                Ipv4Addr::LOCALHOST,
                policy,
                Arc::new(Secrets),
            )
            .await
            .unwrap();
        let mut stream = connect(listen).await;
        stream.write_all(request(origin).as_bytes()).await.unwrap();
        assert!(headers(&mut stream).await.starts_with("HTTP/1.1 403"));
        assert!(
            tokio::time::timeout(Duration::from_millis(30), target.accept())
                .await
                .is_err()
        );
        manager.unregister("vm").await;
    }
}
