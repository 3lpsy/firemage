use super::*;
use tokio::{net::UdpSocket, time::timeout};

#[tokio::test]
async fn queued_reply_cannot_cross_child_generations_or_consume_the_new_budget() {
    let guest = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let destination = Address::Ip("127.0.0.1:443".parse().unwrap());
    let global = Arc::new(Semaphore::new(4));
    let local = Arc::new(Semaphore::new(4));
    let (sender, _receiver) = mpsc::channel(1);
    let mut children = HashMap::from([(destination.clone(), Child { id: 1, sender })]);
    let (returned, mut responses) = mpsc::channel(2);
    returned
        .send(Response {
            flow: 1,
            destination: destination.clone(),
            packet: Packet::new(b"old reply", &global, &local).unwrap(),
        })
        .await
        .unwrap();

    // The old response is already queued when the same destination gets a new child.
    children.get_mut(&destination).unwrap().id = 2;
    returned
        .send(Response {
            flow: 2,
            destination: destination.clone(),
            packet: Packet::new(b"new", &global, &local).unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(global.available_permits(), 2);
    let mut remaining = 3;
    let peer = Some(guest.local_addr().unwrap());
    assert!(
        forward_response(
            responses.recv().await.unwrap(),
            &children,
            peer,
            &mut remaining,
            &relay
        )
        .await
        .unwrap()
        .is_none()
    );
    assert_eq!(
        remaining, 3,
        "stale bytes must not consume the current generation's budget"
    );
    assert_eq!(global.available_permits(), 3);
    assert_eq!(local.available_permits(), 3);
    let mut packet = [0; 128];
    assert!(
        timeout(Duration::from_millis(50), guest.recv_from(&mut packet))
            .await
            .is_err()
    );

    assert!(
        forward_response(
            responses.recv().await.unwrap(),
            &children,
            peer,
            &mut remaining,
            &relay
        )
        .await
        .unwrap()
        .is_some()
    );
    let (length, source) = timeout(Duration::from_secs(1), guest.recv_from(&mut packet))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source, relay.local_addr().unwrap());
    assert_eq!(
        decode_datagram(&packet[..length]).unwrap(),
        (destination, b"new".as_slice())
    );
    assert_eq!(remaining, 0);
    assert_eq!(global.available_permits(), 4);
    assert_eq!(local.available_permits(), 4);
}
