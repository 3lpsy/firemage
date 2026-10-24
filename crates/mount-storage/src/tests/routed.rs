use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};

#[derive(Clone)]
struct Route(std::net::SocketAddr);
#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for Route {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}
#[async_trait::async_trait]
impl crate::RequestAuthorizer for Route {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
    async fn routed_client(&self) -> anyhow::Result<Option<firemage_outbound::RoutedClient>> {
        Ok(Some(firemage_outbound::RoutedClient::new(
            firemage_outbound::ClientPolicy {
                proxy: Some(serde_json::from_value(
                    serde_json::json!({"url":format!("http://{}",self.0),"dns":"proxy"}),
                )?),
                require_proxy: true,
                ..Default::default()
            },
            serde_json::from_value(serde_json::json!("proxy"))?,
            firemage_outbound::PublicResolver::default(),
            firemage_outbound::DelegatedHosts::new(vec!["storage.invalid".into()])?,
            Arc::new(Secrets),
            Arc::new(self.clone()),
            None,
        )?))
    }
}

#[tokio::test]
async fn explicit_proxy_dns_covers_recovery_and_signed_object_requests() {
    let (endpoint, fixture, observer) = fixture::start_tracked().await;
    let template = storage_at(endpoint.clone()).await;
    let destination = endpoint.strip_prefix("http://").unwrap().to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = Route(listener.local_addr().unwrap());
    let proxy = tokio::spawn(async move {
        let mut tunnels = JoinSet::new();
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let destination = destination.clone();
            tunnels.spawn(async move {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                assert!(request.starts_with(b"CONNECT storage.invalid:80 HTTP/1.1\r\n"));
                socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                let mut upstream = TcpStream::connect(destination).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut upstream).await;
            });
        }
    });
    let mut grant = template.grant().clone();
    grant.endpoint = "http://storage.invalid".into();
    grant.allow_private = false;
    let storage = S3Storage::new_routed(
        grant,
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
        Arc::new(route),
    )
    .unwrap();
    storage.ensure_namespace().await.unwrap();
    storage.recover_uploads().await.unwrap();
    observer.insert_raw("shared/proxied", b"remote-dns").await;
    let path = RelativePath::new(b"proxied".as_slice()).unwrap();
    let before = observer.counts().await.body_gets;
    assert_eq!(storage.scan().await.unwrap()[&path], file(b"remote-dns"));
    assert_eq!(observer.counts().await.body_gets - before, 1);
    proxy.abort();
    let _ = proxy.await;
    assert!(storage.scan().await.is_err());
    fixture.abort();
}
