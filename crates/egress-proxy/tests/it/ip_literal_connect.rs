use firemage_egress_policy::EgressPolicy;
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use firemage_test_support::reserve_port;
use serde_json::json;
use std::{net::IpAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, ServerName, pem::PemObject},
    },
};

#[allow(dead_code)]
use crate::common::websocket as support;

#[tokio::test]
async fn ip_literal_destinations_proxy_both_schemes_and_reject_bad_connect_hosts() {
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
            cases.push((host, port, tls));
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
    let port = reserve_port();
    let policy: EgressPolicy = serde_json::from_value(json!({
        "http":{"port":port,"rules":rules,"upstream_ca_pem":origin_ca}
    }))
    .unwrap();
    manager
        .register(
            "literal-guest",
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            policy,
            Arc::new(NoSecrets),
        )
        .await
        .unwrap();
    // A guest client that trusts only the manager's CA, from the guest's source address.
    let mut roots = rustls::RootCertStore::empty();
    let ca = manager.ca_certificate_pem();
    roots
        .add(CertificateDer::from_pem_slice(ca.as_bytes()).unwrap())
        .unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    for &case in &cases {
        let allowed = fetch(port, &connector, case, "/allowed").await;
        assert!(
            allowed.starts_with("HTTP/1.1 200") && allowed.ends_with("ipv6-origin-ok"),
            "{case:?}: {allowed}"
        );
        let denied = fetch(port, &connector, case, "/denied").await;
        assert!(denied.starts_with("HTTP/1.1 403"), "{case:?}: {denied}");
    }
    // Unbracketed, mismatched and duplicate Host headers stay denied for an IPv6 literal CONNECT.
    let (_, target, _) = cases.iter().find(|case| case.0 == "::1" && case.2).unwrap();
    for host in [
        format!("::1:{target}"),
        format!("127.0.0.1:{target}"),
        format!("[::1]:{target}\r\nhost: [::1]:{target}"),
    ] {
        let mut stream = support::connect(port).await;
        let request = format!("CONNECT [::1]:{target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let response = tokio::time::timeout(Duration::from_secs(5), support::headers(&mut stream))
            .await
            .unwrap();
        assert!(response.starts_with("HTTP/1.1 403"), "{host}: {response}");
    }
    manager.shutdown().await;
    for origin in origins {
        assert!(
            !origin.is_finished(),
            "origin failed while serving the client"
        );
        origin.abort();
        let _ = origin.await;
    }
}

/// GETs `path` from a `(host, port, tls)` origin through the proxy: absolute-form for HTTP, and
/// inside a bracketed CONNECT tunnel for HTTPS. Returns the head and, on success, the body.
async fn fetch(
    proxy: u16,
    connector: &TlsConnector,
    case: (&str, u16, bool),
    path: &str,
) -> String {
    let (host, origin, tls) = case;
    let authority = if host.contains(':') {
        format!("[{host}]:{origin}")
    } else {
        format!("{host}:{origin}")
    };
    let get = |target: &str| format!("GET {target} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    let mut stream = support::connect(proxy).await;
    if !tls {
        let request = get(&format!("http://{authority}{path}"));
        stream.write_all(request.as_bytes()).await.unwrap();
        return response(&mut stream).await;
    }
    let connect = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    stream.write_all(connect.as_bytes()).await.unwrap();
    let tunnel = support::headers(&mut stream).await;
    assert!(tunnel.starts_with("HTTP/1.1 200"), "{tunnel}");
    let name = ServerName::from(host.parse::<IpAddr>().unwrap());
    let mut stream = connector.connect(name, stream).await.unwrap();
    stream.write_all(get(path).as_bytes()).await.unwrap();
    response(&mut stream).await
}

async fn response<S: AsyncRead + Unpin>(stream: &mut S) -> String {
    let read = async {
        let mut response = support::headers(stream).await;
        if response.starts_with("HTTP/1.1 200") {
            let mut body = [0; 14];
            stream.read_exact(&mut body).await.unwrap();
            response.push_str(&String::from_utf8_lossy(&body));
        }
        response
    };
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .unwrap()
}
