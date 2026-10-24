use firemage_outbound::{
    ClientPolicy, ConnectionAuthorizer, NoSecrets, PublicResolver, RoutedClient,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

struct Authorized;
#[async_trait::async_trait]
impl ConnectionAuthorizer for Authorized {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

pub(super) struct Proxy {
    address: std::net::SocketAddr,
    pub denied: Arc<AtomicBool>,
    targets: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Proxy {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let denied = Arc::new(AtomicBool::new(false));
        let targets = Arc::new(Mutex::new(Vec::new()));
        let recorded = targets.clone();
        let refusal = denied.clone();
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let recorded = recorded.clone();
                let refusal = refusal.clone();
                connections.spawn(async move {
                    let mut header = Vec::new();
                    while !header.ends_with(b"\r\n\r\n") {
                        header.push(socket.read_u8().await.unwrap());
                        assert!(header.len() < 65536);
                    }
                    let header = String::from_utf8(header).unwrap();
                    assert!(header.starts_with("CONNECT "));
                    let target = header.split_whitespace().nth(1).unwrap();
                    recorded.lock().unwrap().push(target.to_owned());
                    if refusal.load(Ordering::Acquire) {
                        socket
                            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                            .await
                            .unwrap();
                        return;
                    }
                    let mut origin = TcpStream::connect(target).await.unwrap();
                    socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut socket, &mut origin).await;
                });
                while let Some(result) = connections.try_join_next() {
                    result.unwrap();
                }
            }
        });
        Self {
            address,
            denied,
            targets,
            task,
        }
    }

    pub fn route(&self, ca: String) -> RoutedClient {
        RoutedClient::new(
            ClientPolicy {
                proxy: Some(
                    serde_json::from_value(serde_json::json!({
                        "url": format!("http://{}", self.address), "dns": "server"
                    }))
                    .unwrap(),
                ),
                require_proxy: true,
                ..Default::default()
            },
            serde_json::from_value(serde_json::json!("server")).unwrap(),
            PublicResolver::new(&["127.0.0.1".into()]),
            Default::default(),
            Arc::new(NoSecrets),
            Arc::new(Authorized),
            Some(ca),
        )
        .unwrap()
    }

    pub fn take_targets(&self) -> Vec<String> {
        std::mem::take(&mut *self.targets.lock().unwrap())
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}
