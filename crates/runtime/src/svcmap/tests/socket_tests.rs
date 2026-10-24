use super::*;

#[tokio::test]
async fn udp_preserves_empty_datagrams_and_ipv6_does_not_claim_ipv4() {
    let ipv6 = bind_udp("[::]:0".parse().unwrap()).unwrap();
    let ipv4 = bind_udp(
        format!("0.0.0.0:{}", ipv6.local_addr().unwrap().port())
            .parse()
            .unwrap(),
    )
    .unwrap();
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    client
        .send_to(
            &[],
            format!("127.0.0.1:{}", ipv4.local_addr().unwrap().port()),
        )
        .await
        .unwrap();
    let mut buffer = [0; 1];
    let (length, peer) = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        ipv4.recv_from(&mut buffer),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(length, 0);
    ipv4.send_to(&buffer[..length], peer).await.unwrap();
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(1), client.recv(&mut buffer))
            .await
            .unwrap()
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn tcp_listener_rebinds_after_active_close_without_sharing_live_listener() {
    use tokio::io::AsyncReadExt;
    let listener = bind_tcp("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = listener.local_addr().unwrap();
    assert!(
        bind_tcp(address).is_err(),
        "two live services must not share a port"
    );
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    let (server, _) = listener.accept().await.unwrap();
    drop(server);
    let mut buffer = [0; 1];
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(1), client.read(&mut buffer))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    drop(client);
    drop(listener);
    let replacement = bind_tcp(address).unwrap();
    assert_eq!(replacement.local_addr().unwrap(), address);
}
