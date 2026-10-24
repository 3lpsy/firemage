use firemage_egress_proxy::{ClientIdentityConnector, ClientIdentityRequest, EgressManager};
use firemage_outbound::{NoSecrets, transport::Stream};
use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{mpsc, oneshot},
};

pub const FIRST: &str = "11111111-1111-4111-8111-111111111111";
pub const SECOND: &str = "22222222-2222-4222-8222-222222222222";
pub struct Attempt {
    pub request: ClientIdentityRequest,
    pub complete: oneshot::Sender<bool>,
}
struct Connector(mpsc::UnboundedSender<Attempt>);
impl ClientIdentityConnector for Connector {
    fn connect(
        &self,
        request: ClientIdentityRequest,
        stream: Stream,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>> {
        let sender = self.0.clone();
        Box::pin(async move {
            let (complete, receiver) = oneshot::channel();
            let cancel = request.cancel.clone();
            sender
                .send(Attempt { request, complete })
                .map_err(|_| anyhow::anyhow!("fixture closed"))?;
            let allowed = tokio::select! { value=receiver => value?, _=cancel.cancelled()=>false };
            anyhow::ensure!(allowed, "client certificate rejected");
            // This fixture checks dispatch; the real worker's TLS protocol has separate tests.
            Ok(stream)
        })
    }
}
pub struct Fixture {
    pub manager: EgressManager,
    pub attempts: mpsc::UnboundedReceiver<Attempt>,
    pub requests: mpsc::UnboundedReceiver<Vec<u8>>,
    pub proxy: u16,
    pub origin: u16,
    _dir: tempfile::TempDir,
    listener: tokio::task::JoinHandle<()>,
}
impl Fixture {
    pub async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = listener.local_addr().unwrap().port();
        let (sender, requests) = mpsc::unbounded_channel();
        let listener = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let sender = sender.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") && head.len() < 32768 {
                        match stream.read_u8().await {
                            Ok(byte) => head.push(byte),
                            Err(_) => break,
                        }
                    }
                    let _ = sender.send(head);
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                });
            }
        });
        let proxy = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = tempfile::tempdir().unwrap();
        let (sender, attempts) = mpsc::unbounded_channel();
        let manager = EgressManager::new(dir.path())
            .await
            .unwrap()
            .with_client_identities(Arc::new(Connector(sender)))
            .unwrap();
        Self {
            manager,
            attempts,
            requests,
            proxy,
            origin,
            _dir: dir,
            listener,
        }
    }
    pub async fn register(&self, vm: &str, guest: u8, key: &str) {
        let policy = serde_json::from_value::<firemage_egress_policy::EgressPolicy>(serde_json::json!({"http": {"port": self.proxy, "rules":[{
            "host":"credential.virtual.test","rewrite_host":"127.0.0.1","port":self.origin,"scheme":"https",
            "upstream":{"mode":"direct"},"allowed_ips":["127.0.0.0/8"],"client_identity":{"identity_id":key}
        }]}})).unwrap();
        policy.validate().unwrap();
        self.manager
            .register(
                vm,
                Ipv4Addr::new(127, 0, 0, guest),
                Ipv4Addr::LOCALHOST,
                policy,
                Arc::new(NoSecrets),
            )
            .await
            .unwrap();
    }
    pub fn client(&self, guest: u8) -> reqwest::Client {
        reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{}", self.proxy)).unwrap())
            .local_address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, guest)))
            .add_root_certificate(
                reqwest::Certificate::from_pem(self.manager.ca_certificate_pem().as_bytes())
                    .unwrap(),
            )
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }
    pub fn get(
        &self,
        guest: u8,
    ) -> tokio::task::JoinHandle<Result<reqwest::Response, reqwest::Error>> {
        let client = self.client(guest);
        let url = format!("https://credential.virtual.test:{}/private", self.origin);
        tokio::spawn(async move { client.get(url).send().await })
    }
    pub async fn attempt(&mut self) -> Attempt {
        tokio::time::timeout(Duration::from_secs(5), self.attempts.recv())
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn request(&mut self) -> Vec<u8> {
        tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .unwrap()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.listener.abort();
    }
}
