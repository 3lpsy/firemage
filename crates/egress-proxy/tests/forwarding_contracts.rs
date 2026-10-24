use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamRoute,
};
use firemage_egress_proxy::EgressManager;
use firemage_request_signing::{SecretResolver, SigningConfig, ValueSource};
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
};

struct Secrets;
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<String> {
        Ok("public-test-key".into())
    }
}

async fn proxy(origin: u16, signed: bool) -> (EgressManager, tempfile::TempDir, u16) {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let rule = HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(UpstreamRoute::Direct),
        action: RuleAction::Allow,
        headers: Default::default(),
        signing: signed.then(|| SigningConfig::HmacSha256 {
            key: ValueSource::Secret {
                secret: "key".into(),
                prefix: String::new(),
            },
            header: "x-signature".into(),
            prefix: String::new(),
        }),
        host: "localhost".into(),
        port: Some(origin),
        scheme: SchemeMatch::Http,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        timeout_secs: Some(30),
    };
    let policy = EgressPolicy {
        http: Some(HttpProxy {
            port,
            rules: vec![rule],
            upstream_ca_pem: None,
        }),
        ..Default::default()
    };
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
    (manager, directory, port)
}

async fn guest(proxy: u16) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    socket
        .connect((Ipv4Addr::LOCALHOST, proxy).into())
        .await
        .unwrap()
}

async fn head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 32768);
        bytes.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn head_retains_get_representation_length_without_a_body() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for method in ["GET", "HEAD"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                assert!(head(&mut stream).await.starts_with(&format!("{method} /object ")));
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n").await.unwrap();
                if method == "GET" {
                    stream.write_all(b"hello").await.unwrap();
                }
            }
        });
        let (_manager, _directory, proxy) = proxy(origin, false).await;
        for method in ["GET", "HEAD"] {
            let mut stream = guest(proxy).await;
            stream.write_all(format!("{method} http://localhost:{origin}/object HTTP/1.1\r\nHost: localhost:{origin}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
            let headers = head(&mut stream).await.to_ascii_lowercase();
            assert!(headers.starts_with("http/1.1 200"));
            assert!(headers.lines().any(|line| line == "content-length: 5"), "{headers}");
            let mut body = Vec::new();
            stream.read_to_end(&mut body).await.unwrap();
            assert_eq!(body.as_slice(), if method == "GET" { &b"hello"[..] } else { &b""[..] });
        }
        server.await.unwrap();
    }).await.unwrap();
}

#[tokio::test]
async fn signed_upload_can_take_longer_than_the_dial_budget() {
    tokio::time::timeout(Duration::from_secs(25), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let headers = head(&mut stream).await.to_ascii_lowercase();
            assert!(headers.starts_with("post /upload "));
            assert!(headers.contains("\r\nx-signature: "));
            let mut body = [0; 6];
            stream.read_exact(&mut body).await.unwrap();
            assert_eq!(&body, b"abcdef");
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await.unwrap();
        });
        let (_manager, _directory, proxy) = proxy(origin, true).await;
        let mut stream = guest(proxy).await;
        stream.write_all(format!("POST http://localhost:{origin}/upload HTTP/1.1\r\nHost: localhost:{origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabc").as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(11)).await;
        stream.write_all(b"def").await.unwrap();
        assert!(head(&mut stream).await.starts_with("HTTP/1.1 200"));
        server.await.unwrap();
    }).await.unwrap();
}
