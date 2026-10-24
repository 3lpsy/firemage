use firemage_egress_policy::EgressPolicy;
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{self, pki_types::PrivatePkcs8KeyDer},
};

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// An allow rule for `host` on the origin port, reached directly through 127.0.0.0/8.
fn rule(host: &str, port: u16, scheme: &str, token: &str, extra: Value) -> Value {
    let mut rule = json!({
        "host": host, "port": port, "scheme": scheme,
        "upstream": {"mode": "direct"}, "allowed_ips": ["127.0.0.0/8"],
        "headers": {"X-Token": token},
    });
    rule.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    rule
}

async fn register(
    guest: u8,
    proxy: u16,
    rules: Value,
    ca: Option<String>,
) -> (EgressManager, tempfile::TempDir) {
    let policy: EgressPolicy = serde_json::from_value(
        json!({"http": {"port": proxy, "rules": rules, "upstream_ca_pem": ca}}),
    )
    .unwrap();
    policy.validate().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let guest = Ipv4Addr::new(127, 0, 0, guest);
    manager
        .register(
            "vm",
            guest,
            Ipv4Addr::LOCALHOST,
            policy,
            Arc::new(NoSecrets),
        )
        .await
        .unwrap();
    (manager, directory)
}

/// A guest client whose proxy URL names `user`, trusting `ca` for intercepted HTTPS.
fn client(guest: u8, proxy: u16, user: Option<&str>, ca: Option<&str>) -> reqwest::Client {
    let userinfo = user.map_or(String::new(), |user| format!("{user}:ignored@"));
    let proxy = reqwest::Proxy::all(format!("http://{userinfo}127.0.0.1:{proxy}")).unwrap();
    let mut builder = reqwest::Client::builder()
        .proxy(proxy)
        .local_address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, guest)));
    if let Some(ca) = ca {
        builder =
            builder.add_root_certificate(reqwest::Certificate::from_pem(ca.as_bytes()).unwrap());
    }
    builder.build().unwrap()
}

/// Answers every request with 200 and reports its lower-cased request head.
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    heads: mpsc::UnboundedSender<String>,
) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let Ok(byte) = stream.read_u8().await else {
            return;
        };
        head.push(byte);
    }
    let _ = heads.send(String::from_utf8_lossy(&head).to_lowercase());
    let _ = stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .await;
}

/// A plain or TLS (`localhost` certificate) origin; returns its port, CA and request heads.
async fn origin(tls: bool) -> (u16, Option<String>, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (heads, received) = mpsc::unbounded_channel();
    let generated = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let ca = tls.then(|| generated.cert.pem());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![generated.cert.der().clone()],
            PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()).into(),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (heads, acceptor) = (heads.clone(), acceptor.clone());
            tokio::spawn(async move {
                if !tls {
                    return serve(stream, heads).await;
                }
                if let Ok(stream) = acceptor.accept(stream).await {
                    serve(stream, heads).await;
                }
            });
        }
    });
    (port, ca, received)
}

#[tokio::test]
async fn plain_http_labels_select_credentials_and_unlabelled_requests_stay_generic() {
    let (origin, _, mut heads) = origin(false).await;
    let proxy = free_port();
    let rules = json!([
        rule(
            "localhost",
            origin,
            "http",
            "claude-token",
            json!({"clients": ["claude"]})
        ),
        rule("localhost", origin, "http", "generic-token", json!({})),
    ]);
    let _registered = register(2, proxy, rules, None).await;
    let url = format!("http://localhost:{origin}/");
    for (user, token) in [
        (Some("claude"), "claude-token"),
        (None, "generic-token"),
        (Some("codex"), "generic-token"),
    ] {
        let response = client(2, proxy, user, None).get(&url).send().await.unwrap();
        assert_eq!(response.status(), 200, "{user:?}");
        let head = heads.recv().await.unwrap();
        assert!(
            head.contains(&format!("x-token: {token}")),
            "{user:?}: {head}"
        );
        assert!(!head.contains("proxy-authorization"), "{head}");
    }
    let invalid = client(2, proxy, Some("Claude"), None)
        .get(&url)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 403);
    assert!(heads.try_recv().is_err());
}

#[tokio::test]
async fn connect_labels_and_rewrites_reach_the_real_host_over_verified_tls() {
    let (origin, origin_ca, mut heads) = origin(true).await;
    let proxy = free_port();
    let rewrite = |extra: Value| {
        let mut extra = extra;
        extra["rewrite_host"] = json!("localhost");
        extra
    };
    let rules = json!([
        rule(
            "claude.virtual.test",
            origin,
            "https",
            "claude-token",
            rewrite(json!({"clients": ["claude"]}))
        ),
        rule(
            "claude.virtual.test",
            origin,
            "https",
            "generic-token",
            rewrite(json!({}))
        ),
    ]);
    let (manager, _directory) = register(3, proxy, rules, origin_ca).await;
    let ca = manager.ca_certificate_pem();
    let url = format!("https://claude.virtual.test:{origin}/v1");
    for (user, token) in [(Some("claude"), "claude-token"), (None, "generic-token")] {
        let response = client(3, proxy, user, Some(&ca))
            .get(&url)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{user:?}");
        let head = heads.recv().await.unwrap();
        assert!(
            head.contains(&format!("host: localhost:{origin}")),
            "{head}"
        );
        assert!(
            head.contains(&format!("x-token: {token}")),
            "{user:?}: {head}"
        );
    }
    let denied = client(3, proxy, Some("bad_label"), Some(&ca))
        .get(&url)
        .send()
        .await;
    assert!(denied.is_err(), "CONNECT with an invalid label is refused");
}
