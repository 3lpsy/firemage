use crate::common::websocket as support;
use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use support::*;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    request: String,
    recorder: &Recorder,
) {
    // First frame is coalesced with handshake to exercise Hyper's buffered bytes.
    let frames=b"\x01\x81\0\0\0\0x\x80\x81\0\0\0\0y\x89\x80\0\0\0\0\x82\x82\0\0\0\0\x00\xff\x88\x80\0\0\0\0";
    let mut write = request.into_bytes();
    write.extend_from_slice(frames);
    stream.write_all(&write).await.unwrap();
    let response = headers(stream).await;
    assert!(
        response.starts_with("HTTP/1.1 101"),
        "{response:?}; proxy reasons: {:?}",
        recorder
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| event.reason.as_deref())
            .collect::<Vec<_>>()
    );
    let mut greeting = [0; 4];
    stream.read_exact(&mut greeting).await.unwrap();
    assert_eq!(&greeting, b"\x81\x02hi");
    let mut result = vec![0; frames.len()];
    stream.read_exact(&mut result).await.unwrap();
    assert_eq!(result, frames);
}
#[tokio::test]
async fn ws_and_intercepted_wss_relay_buffered_frames_and_close_on_revocation() {
    for tls in [false, true] {
        let (origin, ca) = origin(tls).await;
        let dir = tempfile::tempdir().unwrap();
        let recorder = Arc::new(Recorder::default());
        let manager = EgressManager::new_with_sink(dir.path(), recorder.clone())
            .await
            .unwrap();
        let listen = reserve_port();
        let mut policy = policy(listen, origin);
        policy.http.as_mut().unwrap().upstream_ca_pem = ca;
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
        if tls {
            stream
                .write_all(
                    format!(
                        "CONNECT localhost:{origin} HTTP/1.1\r\nHost: localhost:{origin}\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            assert!(headers(&mut stream).await.starts_with("HTTP/1.1 200"));
            let mut stream = tls_client(stream, &manager.ca_certificate_pem()).await;
            exchange(
                &mut stream,
                request(origin).replace("ws://", "wss://"),
                &recorder,
            )
            .await;
            manager.unregister("vm").await;
            assert!(
                tokio::time::timeout(Duration::from_secs(1), stream.read_u8())
                    .await
                    .unwrap()
                    .is_err()
            );
        } else {
            exchange(&mut stream, request(origin), &recorder).await;
            manager.unregister("vm").await;
            assert!(
                tokio::time::timeout(Duration::from_secs(1), stream.read_u8())
                    .await
                    .unwrap()
                    .is_err()
            );
        }
        let events = recorder.0.lock().unwrap();
        let sessions: Vec<_> = events
            .iter()
            .filter(|e| {
                e.detail
                    .as_ref()
                    .is_some_and(|d| d.get("websocket").is_some())
            })
            .collect();
        assert!(sessions.len() >= 2);
        assert_eq!(
            sessions[0].detail.as_ref().unwrap()["websocket"]["state"],
            "open"
        );
        let last = sessions.last().unwrap();
        assert_eq!(
            last.detail.as_ref().unwrap()["websocket"]["state"],
            "closed"
        );
        assert_eq!(
            last.detail.as_ref().unwrap()["websocket"]["termination"],
            "cancelled"
        );
        assert!(last.bytes_in > 0 && last.bytes_out > 0);
        assert_eq!(last.path.as_deref(), Some("/events?token"));
        assert_eq!(
            last.headers.as_ref().unwrap()["sec-websocket-key"],
            "<redacted>"
        );
    }
}
#[tokio::test]
async fn disabled_first_match_and_denies_block_without_connecting() {
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = target.local_addr().unwrap().port();
    for deny in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let manager = EgressManager::new(dir.path()).await.unwrap();
        let listen = reserve_port();
        let mut policy = policy(listen, origin);
        let mut first = policy.http.as_ref().unwrap().rules[0].clone();
        first.websocket = None;
        if deny {
            first.action = firemage_egress_policy::RuleAction::Deny;
            first.upstream = None;
        }
        policy.http.as_mut().unwrap().rules.insert(0, first);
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
        assert!(headers(&mut stream).await.starts_with("HTTP/1.1 403"));
        assert!(
            tokio::time::timeout(Duration::from_millis(30), target.accept())
                .await
                .is_err()
        );
        manager.unregister("vm").await;
    }
}
#[tokio::test]
async fn ws_and_wss_through_authenticated_http_https_and_socks_proxies() {
    for scheme in ["http", "https", "socks5"] {
        for tls in [false, true] {
            eprintln!("WebSocket upstream={scheme} origin_tls={tls}");
            let (origin, ca) = origin(tls).await;
            let (route, task) = upstream::proxy(scheme, origin).await;
            let directory = tempfile::tempdir().unwrap();
            let recorder = Arc::new(Recorder::default());
            let manager = EgressManager::new_with_sink(directory.path(), recorder.clone())
                .await
                .unwrap();
            let listen = reserve_port();
            let mut policy = policy(listen, origin);
            let http = policy.http.as_mut().unwrap();
            http.upstream_ca_pem = ca;
            http.rules[0].upstream = Some(route);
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
            if tls {
                stream.write_all(format!("CONNECT localhost:{origin} HTTP/1.1\r\nHost: localhost:{origin}\r\n\r\n").as_bytes()).await.unwrap();
                assert!(headers(&mut stream).await.starts_with("HTTP/1.1 200"));
                let mut stream = tls_client(stream, &manager.ca_certificate_pem()).await;
                exchange(
                    &mut stream,
                    request(origin).replace("ws://", "wss://"),
                    &recorder,
                )
                .await;
            } else {
                exchange(&mut stream, request(origin), &recorder).await;
            }
            manager.unregister("vm").await;
            task.await.unwrap();
        }
    }
}
