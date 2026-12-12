#![cfg(test)]

//! Sets process-wide host TLS trust, so this check runs in its own test executable.
#![allow(unsafe_code)]
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::{self, pki_types::PrivateKeyDer};
use tower::ServiceExt;

const CANARY: &str = "fixture-route-canary";

#[test]
fn failed_git_asset_apply_keeps_remote_text_out_of_the_response_and_log() {
    let directory = tempfile::tempdir().unwrap();
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let trust = directory.path().join("trust.pem");
    std::fs::write(&trust, certificate.cert.pem()).unwrap();
    // SAFETY: set before any runtime thread starts; nothing else runs in this executable.
    unsafe { std::env::set_var("SSL_CERT_FILE", &trust) };
    // One runtime thread keeps spawned tasks inside the thread-local log capture.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(apply(directory, certificate));
}

// Answers every Git request with a valid advertisement header and a server-sent ERR line.
async fn rejecting_forge(certificate: rcgen::CertifiedKey) -> u16 {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificate.cert.der().clone()],
        PrivateKeyDer::Pkcs8(certificate.key_pair.serialize_der().into()),
    )
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let mut stream = acceptor.accept(socket).await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                let line = format!("ERR {CANARY}\n");
                let body = format!(
                    "001e# service=git-upload-pack\n0000{:04x}{line}",
                    line.len() + 4
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-git-upload-pack-advertisement\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            });
        }
    });
    port
}

async fn apply(directory: tempfile::TempDir, certificate: rcgen::CertifiedKey) {
    let port = rejecting_forge(certificate).await;
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    firemage_queries::add_user(&db, "admin".into(), Some(hash), true, None)
        .await
        .unwrap();
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("files")),
            kernel_dir: Some(directory.path().join("kernels")),
            outbound_private_hosts: Some(vec!["localhost".into(), "127.0.0.1".into()]),
            ..Default::default()
        },
    );
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let login = router
        .clone()
        .oneshot(
            Request::post("/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"username":"admin","password":"test-password-123"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let login: Value =
        serde_json::from_slice(&to_bytes(login.into_body(), 65536).await.unwrap()).unwrap();
    let document = json!({"version": 1, "assets": [{
        "alias": "repo", "url": format!("https://localhost:{port}/team/repo.git"),
        "connection": {"route": {"mode": "direct"}}, "git": {"reference": {"kind": "default_branch"}}
    }]});
    let (guard, captured) = firemage_logging::capture(tracing::Level::DEBUG);
    let response = router
        .oneshot(
            Request::post("/v1/manifests/apply")
                .header("content-type", "application/json")
                .header(
                    "authorization",
                    format!("Bearer {}", login["token"].as_str().unwrap()),
                )
                .body(Body::from(
                    json!({"document": document, "start": []}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    drop(guard);
    let log = captured.text();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(body.contains("Git fetch failed"), "{body}");
    assert!(log.contains("Git asset fetch failed"), "{log}");
    assert!(log.contains("libgit2 class"), "{log}");
    for text in [&body, &log] {
        assert!(!text.contains(CANARY), "{text}");
        assert!(!text.contains("firemage-https"), "{text}");
    }
}
