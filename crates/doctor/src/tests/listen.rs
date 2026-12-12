use crate::{Status, listen};
use firemage_test_support::reserve_address;
use std::net::Ipv4Addr;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Answers one connection with `response` after reading the request head.
async fn answering(response: &'static str) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request).await;
        stream.write_all(response.as_bytes()).await.unwrap();
    });
    address
}

#[tokio::test]
async fn a_listen_address_is_firemage_foreign_or_free() {
    let firemage = answering(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\n\r\n{\"status\":\"ok\"}",
    )
    .await;
    let check = listen::tcp(firemage, false).await;
    assert_eq!(check.status, Status::Ok, "{}", check.message);
    assert!(check.message.starts_with("Firemage already answers"));
    let foreign = answering("HTTP/1.1 404 Not Found\r\ncontent-length: 4\r\n\r\nnope").await;
    assert_eq!(listen::tcp(foreign, false).await.status, Status::Warn);
    // A reserved port refuses connections, yet the check's own SO_REUSEADDR bind succeeds.
    let free = reserve_address(Ipv4Addr::LOCALHOST);
    let check = listen::tcp(free, false).await;
    assert_eq!(check.status, Status::Ok, "{}", check.message);
    assert!(check.message.ends_with("is free"));
}

#[test]
fn only_a_healthy_firemage_answer_counts() {
    assert!(listen::is_health(
        b"HTTP/1.1 200 OK\r\ncontent-length: 15\r\n\r\n{\"status\":\"ok\"}"
    ));
    assert!(!listen::is_health(b"HTTP/1.1 200 OK\r\n\r\n<html></html>"));
    assert!(!listen::is_health(
        b"HTTP/1.1 503 Service Unavailable\r\n\r\n{\"status\":\"ok\"}"
    ));
    assert!(!listen::is_health(b"SSH-2.0-OpenSSH_9.6\r\n"));
}
