use std::sync::Arc;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Mutex,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{self, pki_types::PrivatePkcs8KeyDer},
};

pub struct Server {
    pub address: std::net::SocketAddr,
    pub ca: Option<String>,
    pub requests: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn request(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> String {
    let mut data = Vec::new();
    while !data.ends_with(b"\r\n\r\n") {
        assert!(data.len() < 16384);
        data.push(stream.read_u8().await.unwrap());
    }
    let header = String::from_utf8(data).unwrap();
    let length = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    assert!(length < 16384);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    header + &String::from_utf8(body).unwrap()
}

impl Server {
    pub async fn http(
        tls: bool,
        reply: impl Fn(&str, usize) -> serde_json::Value + Send + Sync + 'static,
    ) -> Self {
        let (ca, acceptor) = if tls {
            let certificate = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.cert.der().clone()],
                PrivatePkcs8KeyDer::from(certificate.key_pair.serialize_der()).into(),
            )
            .unwrap();
            (
                Some(certificate.cert.pem()),
                Some(TlsAcceptor::from(Arc::new(config))),
            )
        } else {
            (None, None)
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            let mut children = tokio::task::JoinSet::new();
            let reply = Arc::new(reply);
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, seen, reply) = (acceptor.clone(), seen.clone(), reply.clone());
                children.spawn(async move {
                    let mut stream: firemage_outbound::transport::Stream = if let Some(tls) = acceptor {
                        let Ok(stream) = tls.accept(stream).await else { return };
                        Box::new(stream)
                    } else { Box::new(stream) };
                    let text = request(&mut stream).await;
                    let mut seen = seen.lock().await;
                    let body = reply(&text, seen.len());
                    let status = if body.get("error").is_some() {
                        "400 Bad Request"
                    } else {
                        "200 OK"
                    };
                    let body = body.to_string();
                    seen.push(text);
                    drop(seen);
                    let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    stream.write_all(response.as_bytes()).await.unwrap();
                    stream.shutdown().await.unwrap();
                });
            }
        });
        Self {
            address,
            ca,
            requests,
            task,
        }
    }

    pub async fn proxy(destination: std::net::SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            let mut children = tokio::task::JoinSet::new();
            while let Ok((mut stream, _)) = listener.accept().await {
                let seen = seen.clone();
                children.spawn(async move {
                    let text = request(&mut stream).await;
                    assert!(text.starts_with(&format!("CONNECT {destination} HTTP/1.1\r\n")));
                    seen.lock().await.push(text);
                    let mut upstream = tokio::net::TcpStream::connect(destination).await.unwrap();
                    stream
                        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                        .await
                        .unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
                });
            }
        });
        Self {
            address,
            ca: None,
            requests,
            task,
        }
    }
}
