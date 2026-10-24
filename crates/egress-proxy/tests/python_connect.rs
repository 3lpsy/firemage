use firemage_egress_policy::EgressPolicy;
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use serde_json::json;
use std::sync::Arc;
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command};
use tokio_rustls::{TlsAcceptor, rustls};

#[allow(dead_code)]
#[path = "websocket/support.rs"]
mod support;

#[tokio::test]
async fn strict_python_fixture_proxies_both_destination_families_and_rejects_bad_connect_hosts() {
    let certificate =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "::1".into()]).unwrap();
    let origin_ca = certificate.cert.pem();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificate.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(certificate.key_pair.serialize_der()).into(),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let mut cases = Vec::new();
    let mut rules = Vec::new();
    let mut origins = Vec::new();
    for (host, prefix) in [("127.0.0.1", 32), ("::1", 128)] {
        for tls in [false, true] {
            let listener = TcpListener::bind((host, 0)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            cases.push(json!({"host":host,"port":port,"tls":tls}));
            rules.push(json!({"host":host,"port":port,"scheme":if tls {"https"} else {"http"},
                "path_prefix":"/allowed","methods":["GET"],"allowed_ips":[format!("{host}/{prefix}")],
                "upstream":{"mode":"direct"}}));
            let acceptor = acceptor.clone();
            origins.push(tokio::spawn(async move {
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut stream: firemage_outbound::transport::Stream = if tls {
                        Box::new(acceptor.accept(stream).await.unwrap())
                    } else {
                        Box::new(stream)
                    };
                    let request = support::headers(&mut stream).await;
                    assert!(request.starts_with("GET /allowed HTTP/1.1"), "{request}");
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\n\r\nipv6-origin-ok")
                        .await
                        .unwrap();
                    stream.shutdown().await.unwrap();
                }
            }));
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let port = support::port();
    let policy: EgressPolicy = serde_json::from_value(json!({
        "http":{"port":port,"rules":rules,"upstream_ca_pem":origin_ca}
    }))
    .unwrap();
    manager
        .register(
            "python-fixture",
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            policy,
            Arc::new(NoSecrets),
        )
        .await
        .unwrap();
    let ca = directory.path().join("python-ca.pem");
    std::fs::write(&ca, manager.ca_certificate_pem()).unwrap();
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/python_connect.py"
            ))
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tests-infra/scripts/vm/ipv6_guest.py"
            ))
            .arg(port.to_string())
            .arg(ca)
            .arg(serde_json::to_string(&cases).unwrap())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    manager.shutdown().await;
    for origin in origins {
        assert!(!origin.is_finished(), "origin failed while serving fixture");
        origin.abort();
        let _ = origin.await;
    }
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
