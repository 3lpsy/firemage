use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{self, pki_types::pem::PemObject},
};

pub struct Server {
    pub url: String,
    pub proxy: String,
    pub arrived: mpsc::UnboundedReceiver<oneshot::Sender<()>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
impl Server {
    pub async fn new(path: &std::path::Path) -> Self {
        let cert = rustls::pki_types::CertificateDer::from_pem_file(path.join("cert.pem")).unwrap();
        let key = rustls::pki_types::PrivateKeyDer::from_pem_file(path.join("key.pem")).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
        let tls = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sent, arrived) = mpsc::unbounded_channel();
        let origin = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let tls = tls.clone();
                let sent = sent.clone();
                tasks.spawn(async move {
                    let Ok(mut stream) = tls.accept(stream).await else {
                        return;
                    };
                    headers(&mut stream).await;
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nk")
                        .await
                        .unwrap();
                    let (release, wait) = oneshot::channel();
                    sent.send(release).unwrap();
                    if wait.await.is_ok() {
                        let _ = stream.write_all(b"rn").await;
                    }
                });
            }
        });
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
        let proxy_task = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            loop {
                let (mut stream, _) = proxy.accept().await.unwrap();
                tasks.spawn(async move {
                    let request = headers(&mut stream).await;
                    assert!(request.starts_with(&format!("CONNECT {address} HTTP/1.1\r\n")));
                    let mut destination = TcpStream::connect(address).await.unwrap();
                    stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut destination).await;
                });
            }
        });
        Self {
            url: format!("https://{address}/kernel"),
            proxy: proxy_url,
            arrived,
            tasks: vec![origin, proxy_task],
        }
    }
    pub async fn wait(&mut self) -> oneshot::Sender<()> {
        tokio::time::timeout(std::time::Duration::from_secs(5), self.arrived.recv())
            .await
            .unwrap()
            .unwrap()
    }
}
async fn headers(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() < 65536);
    }
    String::from_utf8(bytes).unwrap()
}
