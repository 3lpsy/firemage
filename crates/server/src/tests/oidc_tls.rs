use openssl::{
    asn1::Asn1Time,
    bn::BigNum,
    hash::MessageDigest,
    pkey::PKey,
    rsa::Rsa,
    x509::{
        X509, X509NameBuilder,
        extension::{BasicConstraints, SubjectAlternativeName},
    },
};
use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer},
    },
};

pub(crate) fn certificate(serial: u32) -> (String, TlsAcceptor) {
    let root_key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", &format!("test root {serial}"))
        .unwrap();
    let name = name.build();
    let mut root = X509::builder().unwrap();
    root.set_version(2).unwrap();
    root.set_serial_number(&BigNum::from_u32(serial).unwrap().to_asn1_integer().unwrap())
        .unwrap();
    root.set_subject_name(&name).unwrap();
    root.set_issuer_name(&name).unwrap();
    root.set_pubkey(&root_key).unwrap();
    root.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    root.set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    root.append_extension(BasicConstraints::new().critical().ca().build().unwrap())
        .unwrap();
    root.sign(&root_key, MessageDigest::sha256()).unwrap();
    let root = root.build();
    let mut leaf_name = X509NameBuilder::new().unwrap();
    leaf_name.append_entry_by_text("CN", "localhost").unwrap();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    cert.set_serial_number(
        &BigNum::from_u32(serial + 100)
            .unwrap()
            .to_asn1_integer()
            .unwrap(),
    )
    .unwrap();
    cert.set_subject_name(&leaf_name.build()).unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_pubkey(&key).unwrap();
    cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    cert.set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    cert.append_extension(BasicConstraints::new().critical().build().unwrap())
        .unwrap();
    cert.append_extension(
        SubjectAlternativeName::new()
            .ip("127.0.0.1")
            .build(&cert.x509v3_context(Some(&root), None))
            .unwrap(),
    )
    .unwrap();
    cert.sign(&root_key, MessageDigest::sha256()).unwrap();
    let cert = cert.build();
    let pem = String::from_utf8(root.to_pem().unwrap()).unwrap();
    let key = PrivateKeyDer::try_from(key.private_key_to_der().unwrap()).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![CertificateDer::from(cert.to_der().unwrap())], key)
    .unwrap();
    (pem, TlsAcceptor::from(Arc::new(config)))
}

async fn headers(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> anyhow::Result<String> {
    let mut data = Vec::new();
    while !data.ends_with(b"\r\n\r\n") {
        anyhow::ensure!(data.len() < 16384, "headers too large");
        data.push(stream.read_u8().await?);
    }
    Ok(String::from_utf8(data)?)
}

#[tokio::test]
async fn oidc_https_proxy_and_destination_use_independent_certificate_roots() {
    let (destination_ca, destination_tls) = certificate(1);
    let (proxy_ca, proxy_tls) = certificate(2);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = listener.local_addr().unwrap();
    let issuer = format!("https://{destination}");
    let document = serde_json::json!({"issuer":issuer}).to_string();
    let provider = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = destination_tls.clone();
            let document = document.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = tls.accept(stream).await else {
                    return;
                };
                let Ok(request) = headers(&mut stream).await else {
                    return;
                };
                assert!(request.starts_with("GET /.well-known/openid-configuration HTTP/1.1\r\n"));
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{document}",
                    document.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = listener.local_addr().unwrap();
    let proxy = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = proxy_tls.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = tls.accept(stream).await else {
                    return;
                };
                let Ok(request) = headers(&mut stream).await else {
                    return;
                };
                assert!(request.starts_with(&format!("CONNECT {destination} HTTP/1.1\r\n")));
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
    let ca_file = directory.path().join("issuer.pem");
    std::fs::write(&ca_file, &destination_ca).unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut app = crate::App::new(firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            oidc_issuer: Some(issuer),
            oidc_client_id: Some("test".into()),
            ..Default::default()
        },
    ))
    .unwrap();
    let (owner, id) = crate::tests::oidc_routing::select_proxy(&mut app, proxy_address).await;
    for (revision, upstream_ca, issuer_ca, succeeds) in [
        (1, proxy_ca.clone(), None, false),
        (2, proxy_ca, Some(ca_file.clone()), true),
        (3, destination_ca, Some(ca_file), false),
    ] {
        let update = serde_json::from_value(serde_json::json!({"revision":revision, "alias":"oidc",
            "proxy":{"url":format!("https://{proxy_address}"), "dns":"server", "ca_pem":upstream_ca}})).unwrap();
        firemage_queries::update_upstream_proxy(&app.runtime.db, &owner, &id, &update)
            .await
            .unwrap();
        app.runtime.config.oidc_ca_cert = issuer_ca;
        assert_eq!(
            crate::oidc::discovery(&app).await.is_ok(),
            succeeds,
            "revision {revision}"
        );
    }
    proxy.abort();
    provider.abort();
}
