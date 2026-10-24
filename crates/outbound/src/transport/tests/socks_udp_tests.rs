use super::*;
use firemage_socks_protocol::{Reply, read_greeting, read_request, write_reply};
use tokio::{
    io::AsyncWriteExt,
    net::TcpListener,
    time::{Duration, timeout},
};

#[tokio::test]
async fn relay_selection_uses_verified_peer_and_rejects_unapproved_endpoints() {
    let peer = "192.0.2.1".parse().unwrap();
    let unspecified = Address::Ip("0.0.0.0:40000".parse().unwrap());
    assert_eq!(
        select_relay(&unspecified, peer, &[]).await.unwrap(),
        "192.0.2.1:40000".parse().unwrap()
    );
    for bad in ["192.0.2.1:0", "192.0.2.2:40000", "224.0.0.1:40000"] {
        assert!(
            select_relay(&Address::Ip(bad.parse().unwrap()), peer, &[])
                .await
                .is_err()
        );
    }
    let alternate = Address::Ip("192.0.2.2:40000".parse().unwrap());
    assert!(
        select_relay(&alternate, peer, &["192.0.2.2/32".parse().unwrap()])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn udp_roundtrip_pins_relay_and_ends_with_control_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control_address = listener.local_addr().unwrap();
    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let bound = relay.local_addr().unwrap();
    let peer = tokio::spawn(async move {
        let (mut control, _) = listener.accept().await.unwrap();
        assert_eq!(read_greeting(&mut control).await.unwrap(), [0]);
        control.write_all(&[5, 0]).await.unwrap();
        let request = read_request(&mut control).await.unwrap();
        assert_eq!(request.command, Command::UdpAssociate);
        assert_ne!(request.address.port(), 0);
        write_reply(
            &mut control,
            &Reply {
                code: 0,
                bound: Address::Ip(SocketAddr::new("0.0.0.0".parse().unwrap(), bound.port())),
            },
        )
        .await
        .unwrap();
        (control, relay)
    });
    let control = TcpStream::connect(control_address).await.unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_address = socket.local_addr().unwrap();
    let association = SocksUdpAssociation::negotiate(
        control,
        Arc::new(socket),
        None,
        &[],
        Instant::now() + Duration::from_secs(2),
    )
    .await
    .unwrap();
    let (control, relay) = peer.await.unwrap();
    assert_eq!(association.relay(), bound);
    let destination = Address::Domain {
        host: "proxy-only.example".into(),
        port: 53,
    };
    association.send(&destination, b"request").await.unwrap();
    let mut bytes = [0; 1024];
    let (length, sender) = relay.recv_from(&mut bytes).await.unwrap();
    assert_eq!(sender, client_address);
    assert_eq!(
        decode_datagram(&bytes[..length]).unwrap(),
        (destination.clone(), b"request".as_slice())
    );
    let intruder = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    intruder
        .send_to(
            &encode_datagram(&destination, b"unsolicited").unwrap(),
            client_address,
        )
        .await
        .unwrap();
    relay
        .send_to(
            &encode_datagram(&destination, b"response").unwrap(),
            client_address,
        )
        .await
        .unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), association.receive())
            .await
            .unwrap()
            .unwrap(),
        (destination.clone(), b"response".to_vec())
    );
    drop(control);
    timeout(Duration::from_secs(1), association.control_ended())
        .await
        .unwrap()
        .unwrap();
    assert!(association.send(&destination, b"late").await.is_err());
    assert!(association.receive().await.is_err());
    let (_, retired) = association.into_sockets();
    assert_eq!(retired.local_addr().unwrap(), client_address);
}
