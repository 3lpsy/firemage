#![cfg(test)]

//! Alone in its binary: it lowers the process-wide open-file limit.
#[path = "it/common/mod.rs"]
mod common;
use common::*;
use firemage_svcmap::*;
use firemage_svcmap_proxy::*;
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn descriptor_exhaustion_does_not_end_the_service_listener() {
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = origin.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = origin.accept().await {
            tokio::spawn(async move {
                let mut data = [0u8; 4096];
                let _ = stream.read(&mut data).await;
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                    )
                    .await;
            });
        }
    });
    let route = route("app", "app.example.test");
    let map = map(
        ServiceListener::Http {
            bind: bind(),
            tls: None,
        },
        vec![route.clone()],
    );
    let (address, cancel, _) =
        start(map, TlsMaterial::default(), [(route.id, target)].into()).await;
    let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    let open = std::fs::read_dir("/proc/self/fd").unwrap().count() as u64;
    setrlimit(Resource::RLIMIT_NOFILE, open + 64, hard).unwrap();
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    let mut hog = Vec::new();
    while let Ok(file) = std::fs::File::open("/dev/null") {
        hog.push(file);
    }
    // The proxy's accept fails with EMFILE while every descriptor is taken.
    let pending = socket.connect(address).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop((hog, pending));
    setrlimit(Resource::RLIMIT_NOFILE, soft, hard).unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: app.example.test\r\nConnection: close\r\n\r\n";
    assert!(is_request_ok(address, request).await);
    cancel.cancel();
}

async fn is_request_ok(address: std::net::SocketAddr, bytes: &[u8]) -> bool {
    let Ok(mut stream) = tokio::net::TcpStream::connect(address).await else {
        return false;
    };
    let mut output = Vec::new();
    stream.write_all(bytes).await.is_ok()
        && tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut output))
            .await
            .is_ok_and(|read| read.is_ok())
        && output.starts_with(b"HTTP/1.1 200")
}
