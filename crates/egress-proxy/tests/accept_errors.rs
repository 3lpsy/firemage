//! Alone in its binary: it lowers the process-wide open-file limit.
use firemage_egress_policy::{EgressPolicy, TcpTunnel, UpstreamRoute};
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
};

async fn echo() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    port
}

async fn ensure_echo(stream: &mut TcpStream) {
    stream.write_all(b"ping").await.unwrap();
    let mut reply = [0; 4];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&reply, b"ping");
}

fn guest_socket() -> TcpSocket {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    socket
}

#[tokio::test]
async fn descriptor_exhaustion_does_not_end_a_shared_listener() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let target = echo().await;
    let proxy = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let policy = EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        tunnels: vec![TcpTunnel {
            origin: None,
            connection: None,
            upstream: Some(UpstreamRoute::Direct),
            name: "echo".into(),
            listen_port: proxy,
            destination: firemage_egress_policy::TunnelDestination::Tcp {
                host: "127.0.0.1".into(),
                port: target,
            },
            allowed_ips: vec!["127.0.0.1/32".parse().unwrap()],
        }],
        ..Default::default()
    };
    manager
        .register(
            "vm",
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::LOCALHOST,
            policy,
            Arc::new(NoSecrets),
        )
        .await
        .unwrap();
    let address = format!("127.0.0.1:{proxy}").parse().unwrap();
    let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    let open = std::fs::read_dir("/proc/self/fd").unwrap().count() as u64;
    setrlimit(Resource::RLIMIT_NOFILE, open + 64, hard).unwrap();
    let socket = guest_socket();
    let mut hog = Vec::new();
    while let Ok(file) = std::fs::File::open("/dev/null") {
        hog.push(file);
    }
    // The proxy's accept fails with EMFILE while every descriptor is taken.
    let mut first = socket.connect(address).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(hog);
    setrlimit(Resource::RLIMIT_NOFILE, soft, hard).unwrap();
    ensure_echo(&mut first).await;
    let mut later = guest_socket().connect(address).await.unwrap();
    ensure_echo(&mut later).await;
}
