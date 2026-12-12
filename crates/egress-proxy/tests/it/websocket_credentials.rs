#[allow(dead_code)]
use crate::common::websocket as support;

use firemage_egress_proxy::EgressManager;
use firemage_request_signing::{
    DependencyKind, DependencyRevision, ResolutionStamp, ResolvedSecrets, SecretResolver,
};
use firemage_test_support::reserve_port;
use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct RevocableSecrets(AtomicBool);

#[async_trait::async_trait]
impl SecretResolver for RevocableSecrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        Ok(String::from("credential").into())
    }

    async fn resolve_batch(&self, names: &[String]) -> anyhow::Result<ResolvedSecrets> {
        let mut batch = Secrets.resolve_batch(names).await?;
        if !names.is_empty() {
            batch.stamp.dependencies.push(DependencyRevision {
                owner: "owner".into(),
                kind: DependencyKind::Secret,
                key: "token".into(),
                revision: 1,
                incarnation: "initial".into(),
            });
        }
        Ok(batch)
    }

    async fn ensure_current(&self, _: &ResolutionStamp) -> anyhow::Result<()> {
        anyhow::ensure!(!self.0.load(Ordering::SeqCst), "secret revoked");
        Ok(())
    }
}

#[tokio::test]
async fn injected_secret_revocation_closes_ws_and_intercepted_wss() {
    for tls in [false, true] {
        let (origin, ca) = origin(tls).await;
        let directory = tempfile::tempdir().unwrap();
        let manager = EgressManager::new(directory.path()).await.unwrap();
        let listen = reserve_port();
        let mut policy = policy(listen, origin);
        let http = policy.http.as_mut().unwrap();
        http.upstream_ca_pem = ca;
        http.rules[0].scheme = if tls {
            firemage_egress_policy::SchemeMatch::Https
        } else {
            firemage_egress_policy::SchemeMatch::Http
        };
        http.rules[0].headers.insert(
            "authorization".into(),
            serde_json::from_value(serde_json::json!({"secret":"token", "prefix":"Bearer "}))
                .unwrap(),
        );
        let secrets = Arc::new(RevocableSecrets::default());
        manager
            .register(
                "vm",
                Ipv4Addr::new(127, 0, 0, 2),
                Ipv4Addr::LOCALHOST,
                policy,
                secrets.clone(),
            )
            .await
            .unwrap();
        let mut socket = connect(listen).await;
        let mut stream: firemage_outbound::transport::Stream = if tls {
            socket
                .write_all(
                    format!(
                        "CONNECT localhost:{origin} HTTP/1.1\r\nHost: localhost:{origin}\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            assert!(headers(&mut socket).await.starts_with("HTTP/1.1 200"));
            Box::new(tls_client(socket, &manager.ca_certificate_pem()).await)
        } else {
            Box::new(socket)
        };
        let request = if tls {
            request(origin).replace("ws://", "wss://")
        } else {
            request(origin)
        };
        stream.write_all(request.as_bytes()).await.unwrap();
        assert!(headers(&mut stream).await.starts_with("HTTP/1.1 101"));
        let mut greeting = [0; 4];
        stream.read_exact(&mut greeting).await.unwrap();
        secrets.0.store(true, Ordering::SeqCst);
        let closed = tokio::time::timeout(Duration::from_secs(2), stream.read_u8()).await;
        manager.unregister("vm").await;
        assert!(
            closed.is_ok_and(|result| result.is_err()),
            "credential revocation left upgraded connection open; tls={tls}"
        );
    }
}
