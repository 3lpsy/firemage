use super::certificates::{Authority, key};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls;

pub struct Session {
    pub certificate: Vec<u8>,
    pub closed: tokio::sync::oneshot::Receiver<()>,
}
pub struct Origin {
    pub port: u16,
    pub sessions: tokio::sync::mpsc::Receiver<Session>,
    task: tokio::task::JoinHandle<()>,
}
impl Origin {
    pub async fn new(ca: &Authority) -> anyhow::Result<Self> {
        let key = key()?;
        let certificate = ca.issue(&key, 2, false)?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots.add(ca.certificate.to_der()?.into())?;
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider.clone(),
        )
        .build()?;
        let configuration = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_client_cert_verifier(verifier)
            .with_single_cert(
                vec![certificate.to_der()?.into()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.private_key_to_pkcs8()?).into(),
            )?;
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(configuration));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let (send, sessions) = tokio::sync::mpsc::channel(16);
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, send) = (acceptor.clone(), send.clone());
                connections.spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let certificate = stream.get_ref().1.peer_certificates().unwrap()[0]
                        .as_ref()
                        .to_vec();
                    let (closed, receive) = tokio::sync::oneshot::channel();
                    if send
                        .send(Session {
                            certificate,
                            closed: receive,
                        })
                        .await
                        .is_err()
                    {
                        return;
                    }
                    let mut headers = Vec::new();
                    while !headers.ends_with(b"\r\n\r\n") && headers.len() < 16384 {
                        let Ok(byte) = stream.read_u8().await else {
                            return;
                        };
                        headers.push(byte);
                    }
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100000\r\n\r\nx")
                        .await;
                    let mut byte = [0; 1];
                    let _ = stream.read(&mut byte).await;
                    let _ = closed.send(());
                });
            }
        });
        Ok(Self {
            port,
            sessions,
            task,
        })
    }
    pub async fn session(&mut self) -> anyhow::Result<Session> {
        tokio::time::timeout(Duration::from_secs(5), self.sessions.recv())
            .await?
            .ok_or_else(|| anyhow::anyhow!("TLS origin ended"))
    }
}
impl Drop for Origin {
    fn drop(&mut self) {
        self.task.abort();
    }
}
