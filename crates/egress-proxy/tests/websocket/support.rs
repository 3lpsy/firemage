use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamRoute, WebSocketOptions,
};
use firemage_egress_proxy::{EgressSink, ProxyEvent, WebSocketSink};
use std::{
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
};
use tokio_rustls::rustls::pki_types::{CertificateDer, pem::PemObject};

pub const RESPONSE:&[u8]=b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
pub struct Secrets;
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for Secrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<String> {
        Ok("credential".into())
    }
}
#[derive(Default, Clone)]
pub struct Recorder(pub Arc<Mutex<Vec<ProxyEvent>>>);
impl EgressSink for Recorder {
    fn emit(&self, event: ProxyEvent) {
        self.0.lock().unwrap().push(event);
    }
    fn websocket(&self, event: ProxyEvent) -> Arc<dyn WebSocketSink> {
        self.emit(event);
        Arc::new(self.clone())
    }
}
impl WebSocketSink for Recorder {
    fn update(&self, event: ProxyEvent) {
        self.emit(event);
    }
}
pub fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
pub fn policy(listen: u16, origin: u16) -> EgressPolicy {
    EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        http: Some(HttpProxy {
            port: listen,
            upstream_ca_pem: None,
            rules: vec![HttpRule {
                resolved: None,
                connection: None,
                client_identity: None,
                clients: Vec::new(),
                rewrite_host: None,
                websocket: Some(WebSocketOptions::default()),
                upstream: Some(UpstreamRoute::Direct),
                action: RuleAction::Allow,
                headers: Default::default(),
                signing: None,
                host: "localhost".into(),
                port: Some(origin),
                scheme: SchemeMatch::Any,
                methods: vec!["GET".into()],
                path_prefix: "/".into(),
                allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
                timeout_secs: Some(5),
            }],
        }),
        tunnels: vec![],
    }
}
pub async fn connect(port: u16) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    socket
        .connect((Ipv4Addr::LOCALHOST, port).into())
        .await
        .unwrap()
}
pub fn request(origin: u16) -> String {
    format!(
        "GET ws://localhost:{origin}/events?token=private HTTP/1.1\r\nHost: localhost:{origin}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: https://app.example\r\n\r\n"
    )
}
pub async fn headers<R: AsyncRead + Unpin>(stream: &mut R) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() < 65536);
    }
    String::from_utf8(bytes).unwrap()
}
pub async fn echo<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S) {
    let request = headers(&mut stream).await;
    assert!(request.starts_with("GET /events?token=private HTTP/1.1"));
    assert!(
        request
            .to_ascii_lowercase()
            .contains("origin: https://app.example")
    );
    assert!(!request.to_ascii_lowercase().contains("proxy-authorization"));
    stream.write_all(RESPONSE).await.unwrap();
    stream.write_all(b"\x81\x02hi").await.unwrap();
    let (mut reader, mut writer) = tokio::io::split(stream);
    let _ = tokio::io::copy(&mut reader, &mut writer).await;
}
pub fn tls_server() -> (String, tokio_rustls::TlsAcceptor) {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let pem = cert.cert.pem();
    let key =
        tokio_rustls::rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der());
    let config = tokio_rustls::rustls::ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert.cert.der().clone()], key.into())
    .unwrap();
    (pem, tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}
pub async fn tls_client(
    stream: TcpStream,
    pem: &str,
) -> tokio_rustls::client::TlsStream<TcpStream> {
    let mut roots = tokio_rustls::rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
        roots.add(cert.unwrap()).unwrap();
    }
    let config = tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect("localhost".try_into().unwrap(), stream)
        .await
        .unwrap()
}
pub async fn origin(tls: bool) -> (u16, Option<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (pem, acceptor) = tls_server();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if tls {
                    echo(acceptor.accept(stream).await.unwrap()).await;
                } else {
                    echo(stream).await;
                }
            });
        }
    });
    (port, tls.then_some(pem))
}
