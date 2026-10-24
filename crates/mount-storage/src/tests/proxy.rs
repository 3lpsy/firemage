use super::*;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};

#[tokio::test]
async fn storage_scan_uses_configured_proxy_and_never_falls_back_to_live_origin() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_address = origin.local_addr().unwrap();
    let (endpoint, fixture, observer) = fixture::start_tracked().await;
    let upstream = endpoint.strip_prefix("http://").unwrap().to_owned();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let proxy_task = tokio::spawn(async move {
        let mut tunnels = JoinSet::new();
        loop {
            let (mut connection, _) = proxy.accept().await.unwrap();
            let upstream = upstream.clone();
            tunnels.spawn(async move {
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    assert!(headers.len() < 8192);
                    headers.push(connection.read_u8().await.unwrap());
                }
                let headers = String::from_utf8(headers).unwrap();
                assert!(headers.starts_with(&format!("CONNECT {origin_address} HTTP/1.1\r\n")));
                let mut target = TcpStream::connect(upstream).await.unwrap();
                connection
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut connection, &mut target).await;
            });
            while let Some(result) = tunnels.try_join_next() {
                result.unwrap();
            }
        }
    });
    let template = storage_at(format!("http://{origin_address}")).await;
    let policy = firemage_outbound::ClientPolicy {
        proxy: Some(serde_json::from_value(serde_json::json!({"url":proxy_url})).unwrap()),
        require_proxy: true,
        ..Default::default()
    };
    let storage = S3Storage::new(
        template.grant().clone(),
        policy,
        Arc::new(Resolver::new(BTreeMap::new()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap();
    observer
        .insert_raw("shared/proxied", b"through-proxy")
        .await;
    let path = RelativePath::new(b"proxied".as_slice()).unwrap();
    assert_eq!(storage.scan().await.unwrap()[&path], file(b"through-proxy"));
    assert_eq!(observer.counts().await.body_gets, 1);
    proxy_task.abort();
    let _ = proxy_task.await;
    assert!(storage.scan().await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), origin.accept())
            .await
            .is_err()
    );
    fixture.abort();
}
