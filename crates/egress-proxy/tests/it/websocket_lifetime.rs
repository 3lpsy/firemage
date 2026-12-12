#[allow(dead_code)]
use crate::common::websocket as support;
use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn upgraded_connections_retain_registration_permits() {
    let (origin, _) = origin(false).await;
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let listen = reserve_port();
    manager
        .register(
            "vm",
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::LOCALHOST,
            policy(listen, origin),
            Arc::new(Secrets),
        )
        .await
        .unwrap();
    let mut sockets = Vec::new();
    for _ in 0..128 {
        let mut stream = connect(listen).await;
        stream.write_all(request(origin).as_bytes()).await.unwrap();
        assert!(headers(&mut stream).await.starts_with("HTTP/1.1 101"));
        sockets.push(stream);
    }
    let mut overflow = connect(listen).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(1), overflow.read_u8())
            .await
            .unwrap()
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(2), manager.unregister("vm"))
        .await
        .unwrap();
}
#[tokio::test]
async fn idle_timeout_records_final_cumulative_state() {
    let (origin, _) = origin(false).await;
    let directory = tempfile::tempdir().unwrap();
    let recorder = Arc::new(Recorder::default());
    let manager = EgressManager::new_with_sink(directory.path(), recorder.clone())
        .await
        .unwrap();
    let listen = reserve_port();
    let mut policy = policy(listen, origin);
    policy.http.as_mut().unwrap().rules[0]
        .websocket
        .as_mut()
        .unwrap()
        .idle_timeout_secs = 10;
    manager
        .register(
            "vm",
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::LOCALHOST,
            policy,
            Arc::new(Secrets),
        )
        .await
        .unwrap();
    let mut stream = connect(listen).await;
    stream.write_all(request(origin).as_bytes()).await.unwrap();
    assert!(headers(&mut stream).await.starts_with("HTTP/1.1 101"));
    let mut greeting = [0; 4];
    stream.read_exact(&mut greeting).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(12), stream.read_u8())
            .await
            .unwrap()
            .is_err()
    );
    manager.unregister("vm").await;
    let events = recorder.0.lock().unwrap();
    let last = events.last().unwrap();
    assert_eq!(
        last.detail.as_ref().unwrap()["websocket"]["termination"],
        "idle_timeout"
    );
    assert_eq!(last.bytes_in, 4);
    assert_eq!(last.bytes_out, 0);
    let first = &events[0];
    assert_eq!(first.at_ms, last.at_ms);
    assert_eq!(
        first.at_ms,
        first.detail.as_ref().unwrap()["websocket"]["started_at_ms"]
            .as_i64()
            .unwrap()
    );
}

#[tokio::test]
async fn live_policy_replacement_closes_established_websocket_before_returning() {
    let (origin, _) = origin(false).await;
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let listen = reserve_port();
    let mut policy = policy(listen, origin);
    manager
        .register(
            "vm",
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::LOCALHOST,
            policy.clone(),
            Arc::new(Secrets),
        )
        .await
        .unwrap();
    let mut stream = connect(listen).await;
    stream.write_all(request(origin).as_bytes()).await.unwrap();
    assert!(headers(&mut stream).await.starts_with("HTTP/1.1 101"));
    let mut greeting = [0; 4];
    stream.read_exact(&mut greeting).await.unwrap();
    policy.http.as_mut().unwrap().rules[0].websocket = None;
    manager
        .replace_many(vec![firemage_egress_proxy::Replacement {
            unix_grants: Vec::new(),
            id: "vm".into(),
            identity: firemage_wire::NetworkIdentity::new(vec![
                firemage_wire::GuestGateway::new(
                    Ipv4Addr::new(127, 0, 0, 2).into(),
                    Ipv4Addr::LOCALHOST.into(),
                )
                .unwrap(),
            ])
            .unwrap(),
            policy: Some(policy),
            secrets: Arc::new(Secrets),
        }])
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(300), stream.read_u8())
            .await
            .unwrap()
            .is_err()
    );
    manager.unregister("vm").await;
}

#[tokio::test]
async fn stalled_guest_applies_backpressure_and_cancellation_does_not_wait_for_writes() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicU64::new(0));
    let count = sent.clone();
    let upstream = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        headers(&mut stream).await;
        stream.write_all(RESPONSE).await.unwrap();
        let data = [7; 16384];
        loop {
            match stream.write(&data).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    count.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let listen = reserve_port();
    manager
        .register(
            "vm",
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::LOCALHOST,
            policy(listen, origin),
            Arc::new(Secrets),
        )
        .await
        .unwrap();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(1024).unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect((Ipv4Addr::LOCALHOST, listen).into())
        .await
        .unwrap();
    stream.write_all(request(origin).as_bytes()).await.unwrap();
    assert!(headers(&mut stream).await.starts_with("HTTP/1.1 101"));
    let mut stalled = false;
    for _ in 0..50 {
        let before = sent.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        if before > 0 && before == sent.load(Ordering::Relaxed) {
            stalled = true;
            break;
        }
    }
    assert!(
        stalled,
        "upstream must stop making progress when the guest stops reading"
    );
    assert!(
        sent.load(Ordering::Relaxed) < 16 * 1024 * 1024,
        "relay must not consume an unbounded stream"
    );
    tokio::time::timeout(Duration::from_millis(500), manager.unregister("vm"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), upstream)
        .await
        .unwrap()
        .unwrap();
}
