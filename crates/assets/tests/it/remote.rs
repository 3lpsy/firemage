use axum::{Router, http::StatusCode, response::IntoResponse, routing::get, serve::Listener};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, rustls, server::TlsStream};

struct Secure {
    tcp: TcpListener,
    acceptor: TlsAcceptor,
}
impl Listener for Secure {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let (tcp, address) = self.tcp.accept().await.unwrap();
            if let Ok(tls) = self.acceptor.accept(tcp).await {
                return (tls, address);
            }
        }
    }
    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

/// Serves `router` over TLS on loopback; returns its origin and a client that trusts it.
async fn serve(router: Router) -> (String, reqwest::Client) {
    let (origin, certificate) = serve_certified(router).await;
    (origin, client(certificate, None))
}

/// Like `serve`, returning the certificate so tests can build their own client.
async fn serve_certified(router: Router) -> (String, reqwest::Certificate) {
    let names = vec!["127.0.0.1".into(), "localhost".into()];
    let certified = rcgen14::generate_simple_self_signed(names).unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certified.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der()).into(),
    )
    .unwrap();
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://{}", tcp.local_addr().unwrap());
    let listener = Secure {
        tcp,
        acceptor: TlsAcceptor::from(Arc::new(config)),
    };
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let certificate = reqwest::Certificate::from_pem(certified.cert.pem().as_bytes()).unwrap();
    (origin, certificate)
}

fn client(
    certificate: reqwest::Certificate,
    resolver: Option<&firemage_outbound::PublicResolver>,
) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .add_root_certificate(certificate)
        .redirect(reqwest::redirect::Policy::none());
    if let Some(resolver) = resolver {
        builder = builder.dns_resolver(Arc::new(resolver.clone()));
    }
    builder.build().unwrap()
}

#[tokio::test]
async fn remote_disks_follow_https_redirects_to_the_verified_bytes() {
    let router = Router::new()
        .route(
            "/release/disk",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [("location", "/signed/disk?sig=1")],
                    "moved",
                )
            }),
        )
        .route("/signed/disk", get(|| async { "disk bytes" }))
        .route(
            "/loop",
            get(|| async {
                (StatusCode::TEMPORARY_REDIRECT, [("location", "/loop")]).into_response()
            }),
        )
        .route(
            "/downgrade",
            get(|| async { (StatusCode::FOUND, [("location", "http://127.0.0.1:1/disk")]) }),
        );
    let (origin, client) = serve(router).await;
    let options = firemage_assets::RegistryOptions {
        http_client: Some(client),
        ..Default::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let disk = directory.path().join("rootfs.ext4");
    let remote = |path: &str| -> firemage_wire::Asset {
        serde_json::from_value(serde_json::json!({
            "kind":"remote", "url":format!("{origin}{path}"),
            "sha256":hex::encode(Sha256::digest(b"disk bytes")),
        }))
        .unwrap()
    };
    firemage_assets::materialize_with_registry(&remote("/release/disk"), &disk, &options, None)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&disk).unwrap(), b"disk bytes");
    for path in ["/loop", "/downgrade"] {
        let error =
            firemage_assets::materialize_with_registry(&remote(path), &disk, &options, None)
                .await
                .unwrap_err();
        assert!(error.to_string().contains("redirect"), "{path}: {error}");
    }
}

// Each redirect hop passes the public-only check: literal IPs here, names at resolution.
#[tokio::test]
async fn remote_disk_redirects_to_private_hosts_are_refused_unless_allowlisted() {
    let disk_requests = Arc::new(AtomicUsize::new(0));
    let observed = disk_requests.clone();
    let router = Router::new()
        .route(
            "/metadata",
            get(|| async {
                let location = "https://169.254.169.254/latest/disk";
                (StatusCode::FOUND, [("location", location)])
            }),
        )
        .route(
            "/loopback-name",
            get(|headers: axum::http::HeaderMap| async move {
                let host = headers["host"]
                    .to_str()
                    .unwrap()
                    .replace("127.0.0.1", "localhost");
                let location = format!("https://{host}/disk");
                (StatusCode::FOUND, [("location", location)])
            }),
        )
        .route(
            "/disk",
            get(move || {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    "disk bytes"
                }
            }),
        );
    let (origin, certificate) = serve_certified(router).await;
    let directory = tempfile::tempdir().unwrap();
    let disk = directory.path().join("rootfs.ext4");
    let fetch = |path: &str, allowed: &[&str]| {
        let resolver = firemage_outbound::PublicResolver::new(
            &allowed
                .iter()
                .map(|host| host.to_string())
                .collect::<Vec<_>>(),
        );
        let options = firemage_assets::RegistryOptions {
            http_client: Some(client(certificate.clone(), Some(&resolver))),
            public_only: Some(resolver),
            ..Default::default()
        };
        let remote: firemage_wire::Asset = serde_json::from_value(serde_json::json!({
            "kind":"remote", "url":format!("{origin}{path}"),
            "sha256":hex::encode(Sha256::digest(b"disk bytes")),
        }))
        .unwrap();
        let disk = disk.clone();
        async move { firemage_assets::materialize_with_registry(&remote, &disk, &options, None).await }
    };
    let error = fetch("/disk", &[]).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("public destination"),
        "{error:#}"
    );
    for (path, message) in [
        ("/metadata", "public destination"),
        ("/loopback-name", "resource connection failed"),
    ] {
        let error = fetch(path, &["127.0.0.1"]).await.unwrap_err();
        assert!(format!("{error:#}").contains(message), "{path}: {error:#}");
        assert_eq!(disk_requests.load(Ordering::SeqCst), 0);
        assert!(!disk.exists());
    }
    fetch("/loopback-name", &["127.0.0.1", "localhost"])
        .await
        .unwrap();
    assert_eq!(disk_requests.load(Ordering::SeqCst), 1);
    assert_eq!(std::fs::read(&disk).unwrap(), b"disk bytes");
}

// reqwest errors name the full URL; presigned query values must not reach the error text.
#[tokio::test]
async fn remote_disk_errors_keep_the_status_and_drop_presigned_values() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let router = Router::new()
        .route(
            "/release/disk",
            get(|| async {
                let location = format!("/signed/disk?X-Amz-Signature={SENTINEL}");
                (StatusCode::FOUND, [("location", location)])
            }),
        )
        .route("/signed/disk", get(|| async { StatusCode::FORBIDDEN }));
    let (origin, client) = serve(router).await;
    let options = firemage_assets::RegistryOptions {
        http_client: Some(client),
        ..Default::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let disk = directory.path().join("rootfs.ext4");
    for path in [
        "/release/disk".to_owned(),
        format!("/gone?token={SENTINEL}"),
    ] {
        let remote: firemage_wire::Asset = serde_json::from_value(serde_json::json!({
            "kind":"remote", "url":format!("{origin}{path}"), "sha256":"00".repeat(32),
        }))
        .unwrap();
        let error = firemage_assets::materialize_with_registry(&remote, &disk, &options, None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("HTTP 40"), "{error}");
        for printed in [
            error.to_string(),
            format!("{error:#}"),
            format!("{error:?}"),
        ] {
            assert!(!printed.contains(SENTINEL), "{printed}");
        }
    }
}
