#[allow(dead_code)]
use crate::common::websocket as support;
use firemage_egress_proxy::EgressManager;
use firemage_test_support::reserve_port;
use std::{net::Ipv4Addr, sync::Arc};
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn negotiated_extensions_are_preserved_without_decoding_or_recording_payloads() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = headers(&mut stream).await;
        assert!(request.contains("private-token"));
        assert!(request.contains("permessage-deflate; client_max_window_bits"));
        assert!(request.contains("credential"));
        let response=String::from_utf8(RESPONSE.to_vec()).unwrap().replace("\r\n\r\n","\r\nSec-WebSocket-Protocol: private-token\r\nSec-WebSocket-Extensions: permessage-deflate; server_max_window_bits=10\r\n\r\n");
        stream.write_all(response.as_bytes()).await.unwrap();
        let mut input = [0; 9];
        stream.read_exact(&mut input).await.unwrap();
        assert_eq!(input, [0xc2, 0x83, 0, 0, 0, 0, 0xff, 0xfe, 0xfd]);
        stream
            .write_all(&[0xc2, 3, 0xff, 0xfe, 0xfd])
            .await
            .unwrap();
    });
    let directory = tempfile::tempdir().unwrap();
    let recorder = Arc::new(Recorder::default());
    let manager = EgressManager::new_with_sink(directory.path(), recorder.clone())
        .await
        .unwrap();
    let listen = reserve_port();
    let mut policy = policy(listen, origin);
    // `ws://` is plain HTTP: credentials need an explicit `http` rule.
    policy.http.as_mut().unwrap().rules[0].scheme = firemage_egress_policy::SchemeMatch::Http;
    policy.http.as_mut().unwrap().rules[0].headers.insert(
        "authorization".into(),
        firemage_egress_policy::ValueSource::Secret {
            secret: "api-key".into(),
            prefix: String::new(),
        },
    );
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
    let request=request(origin).replace("\r\n\r\n","\r\nSec-WebSocket-Protocol: private-token\r\nSec-WebSocket-Extensions: permessage-deflate; client_max_window_bits\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let response = headers(&mut stream).await;
    assert!(response.starts_with("HTTP/1.1 101"));
    assert!(response.contains("private-token"));
    assert!(response.contains("permessage-deflate"));
    stream
        .write_all(&[0xc2, 0x83, 0, 0, 0, 0, 0xff, 0xfe, 0xfd])
        .await
        .unwrap();
    let mut output = [0; 5];
    stream.read_exact(&mut output).await.unwrap();
    assert_eq!(output, [0xc2, 3, 0xff, 0xfe, 0xfd]);
    task.await.unwrap();
    manager.unregister("vm").await;
    let events = recorder.0.lock().unwrap();
    for event in events.iter() {
        let headers = event.headers.as_ref().unwrap();
        assert_eq!(headers["sec-websocket-protocol"], "<redacted>");
        assert_eq!(headers["sec-websocket-extensions"], "<redacted>");
        assert!(!format!("{event:?}").contains("private-token"));
        assert!(!format!("{event:?}").contains("credential"));
    }
}
