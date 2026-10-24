mod common;
use common::*;
use firemage_svcmap::*;
use firemage_svcmap_proxy::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[tokio::test]
async fn hostname_routes_strip_untrusted_forwarded_headers_and_reject_unknown_targets() {
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = origin.local_addr().unwrap();
    let route = route("app", "app.example.test");
    let map = map(
        ServiceListener::Http {
            bind: bind(),
            tls: None,
        },
        vec![route.clone()],
    );
    let (address, cancel, events) =
        start(map, TlsMaterial::default(), [(route.id, target)].into()).await;
    let task = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut data = [0u8; 8192];
        let n = stream.read(&mut data).await.unwrap();
        let text = String::from_utf8_lossy(&data[..n]).to_ascii_lowercase();
        assert!(text.contains("x-forwarded-for: 127.0.0.1"));
        assert!(!text.contains("forged"));
        assert!(text.starts_with("get /hello?secret=value http/1.1"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
            .await
            .unwrap();
    });
    let response=request(address,b"GET /hello?secret=value HTTP/1.1\r\nHost: app.example.test\r\nForwarded: forged\r\nX-Forwarded-For: forged\r\nConnection: close\r\n\r\n").await;
    assert!(response.starts_with(b"HTTP/1.1 200"));
    task.await.unwrap();
    assert!(
        request(
            address,
            b"GET / HTTP/1.1\r\nHost: unknown.test\r\nConnection: close\r\n\r\n"
        )
        .await
        .starts_with(b"HTTP/1.1 404")
    );
    assert!(request(address,b"CONNECT app.example.test:443 HTTP/1.1\r\nHost: app.example.test\r\nConnection: close\r\n\r\n").await.starts_with(b"HTTP/1.1 405"));
    let observations = events.0.lock().unwrap();
    assert!(
        observations
            .iter()
            .any(|e| e.http.as_ref().is_some_and(|h| h.path == "/hello"))
    );
    assert!(!format!("{observations:?}").contains("secret=value"));
    cancel.cancel();
}
#[tokio::test]
async fn websocket_relays_buffered_upgrade_bytes_and_requires_opt_in() {
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = origin.local_addr().unwrap();
    let route = route("app", "app.example.test");
    let (address, cancel, events) = start(
        map(
            ServiceListener::Http {
                bind: bind(),
                tls: None,
            },
            vec![route.clone()],
        ),
        TlsMaterial::default(),
        [(route.id, target)].into(),
    )
    .await;
    let task = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut data = [0u8; 8192];
        let _ = stream.read(&mut data).await.unwrap();
        stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\nserver").await.unwrap();
        let mut bytes = [0u8; 6];
        stream.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"client");
        stream.shutdown().await.unwrap();
    });
    let response=request(address,b"GET /socket?token=private HTTP/1.1\r\nHost: app.example.test\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\nclient").await;
    assert!(response.starts_with(b"HTTP/1.1 101"));
    assert!(response.ends_with(b"server"));
    task.await.unwrap();
    let observations = events.0.lock().unwrap();
    assert!(observations.iter().any(|event| {
        event.protocol == ServiceProtocol::Websocket
            && event.http.as_ref().is_some_and(|http| {
                http.method == "GET" && http.path == "/socket" && http.status == 101
            })
    }));
    assert!(!format!("{observations:?}").contains("token=private"));
    cancel.cancel();
}

#[tokio::test]
async fn streaming_upload_is_not_cut_off_by_response_header_deadline() {
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = origin.local_addr().unwrap();
    let route = route("upload", "app.example.test");
    let mut definition = map(
        ServiceListener::Http {
            bind: bind(),
            tls: None,
        },
        vec![route.clone()],
    );
    definition.limits.handshake_timeout_secs = 1;
    definition.limits.idle_timeout_secs = 5;
    let (address, cancel, _) = start(
        definition,
        TlsMaterial::default(),
        [(route.id, target)].into(),
    )
    .await;
    let task = tokio::spawn(async move {
        let (mut socket, _) = origin.accept().await.unwrap();
        let mut data = Vec::new();
        let mut bytes = [0; 1024];
        while !data.ends_with(b"abc") {
            let n = socket.read(&mut bytes).await.unwrap();
            assert!(n > 0);
            data.extend_from_slice(&bytes[..n]);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
            .await
            .unwrap();
    });
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client.write_all(b"POST /upload HTTP/1.1\r\nHost: app.example.test\r\nContent-Length: 3\r\nConnection: close\r\n\r\na").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    client.write_all(b"b").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    client.write_all(b"c").await.unwrap();
    let mut response = Vec::new();
    client.read_to_end(&mut response).await.unwrap();
    assert!(response.starts_with(b"HTTP/1.1 200"));
    task.await.unwrap();
    cancel.cancel();
}
#[tokio::test]
async fn websocket_disabled_and_conflicting_authorities_fail_before_broker_access() {
    let mut route = route("app", "app.example.test");
    route.websocket = false;
    let (address, cancel, _) = start(
        map(
            ServiceListener::Http {
                bind: bind(),
                tls: None,
            },
            vec![route],
        ),
        TlsMaterial::default(),
        Default::default(),
    )
    .await;
    let response=request(address,b"GET / HTTP/1.1\r\nHost: app.example.test\r\nConnection: Upgrade, close\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").await;
    assert!(response.starts_with(b"HTTP/1.1 403"));
    let response=request(address,b"GET http://other.example.test/ HTTP/1.1\r\nHost: app.example.test\r\nConnection: close\r\n\r\n").await;
    assert!(response.starts_with(b"HTTP/1.1 400"));
    cancel.cancel();
}
