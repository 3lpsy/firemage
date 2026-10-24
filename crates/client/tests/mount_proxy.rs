use firemage_client::Client;
use firemage_outbound::{ClientPolicy, NoSecrets};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::Role},
};

#[tokio::test]
async fn mount_upgrade_and_frames_use_proxy_without_direct_fallback() {
    tokio::time::timeout(Duration::from_secs(30), exercise())
        .await
        .unwrap();
}

async fn exercise() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let policy = ClientPolicy {
        proxy: Some(
            serde_json::from_value(serde_json::json!({
                "url": format!("http://{}", proxy.local_addr().unwrap())
            }))
            .unwrap(),
        ),
        require_proxy: true,
        ..Default::default()
    };
    let base = format!("http://{}", origin.local_addr().unwrap());
    let id = uuid::Uuid::new_v4().to_string();
    let expected = format!(
        "GET {base}/v1/mounts/{id}/source?identity=fixture-directory&rebind=false&revision=1 HTTP/1.1\r\n"
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = proxy.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            assert!(headers.len() < 8192);
            headers.push(socket.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(headers).unwrap();
        assert!(headers.starts_with(&expected));
        assert!(
            headers
                .to_lowercase()
                .contains("authorization: bearer fixture-token\r\n")
        );
        let key = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim())
            })
            .unwrap();
        let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
        socket.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: firemage-mount\r\nX-Firemage-Mount-Epoch: 7\r\n\r\n").as_bytes()).await.unwrap();
        let mut websocket = WebSocketStream::from_raw_socket(socket, Role::Server, None).await;
        websocket
            .send(Message::Binary(b"request".to_vec().into()))
            .await
            .unwrap();
        loop {
            match websocket.next().await.unwrap().unwrap() {
                Message::Ping(_) => websocket.flush().await.unwrap(),
                Message::Binary(bytes) => {
                    assert_eq!(bytes.as_ref(), b"reply");
                    break;
                }
                other => panic!("unexpected frame: {other:?}"),
            }
        }
        websocket.close(None).await.unwrap();
    });
    let client = Client::with_policy(
        &base,
        None,
        Some("fixture-token".into()),
        None,
        &policy,
        &NoSecrets,
    )
    .await
    .unwrap();
    let channel = client
        .mount_channel(&id, "fixture-directory", false, 1)
        .await
        .unwrap();
    assert_eq!(channel.epoch, 7);
    let (worker, application) = std::os::unix::net::UnixStream::pair().unwrap();
    application.set_nonblocking(true).unwrap();
    let mut application = tokio::net::UnixStream::from_std(application).unwrap();
    let relay = tokio::spawn(channel.relay(worker));
    let mut bytes = [0; 7];
    application.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"request");
    application.write_all(b"reply").await.unwrap();
    server.await.unwrap();
    relay.await.unwrap().unwrap();
    assert!(
        client
            .mount_channel(&id, "fixture-directory", false, 1)
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), origin.accept())
            .await
            .is_err()
    );
}
