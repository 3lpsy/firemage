use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, TcpTunnel, UpstreamProxy,
    UpstreamRoute,
};
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use std::{
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
};

fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Counts accepted connections and answers each with a canned response.
async fn counting_listener() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
        }
    });
    (port, count)
}

async fn guest(proxy: u16) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    socket
        .connect(format!("127.0.0.1:{proxy}").parse().unwrap())
        .await
        .unwrap()
}

async fn register(manager: &EgressManager, policy: EgressPolicy) {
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
}

#[tokio::test]
async fn tunnels_without_allowed_ips_never_reach_loopback() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let (target, accepted) = counting_listener().await;
    let listen_port = port();
    let tunnel = |target_host: &str| TcpTunnel {
        origin: None,
        connection: None,
        upstream: Some(UpstreamRoute::Direct),
        name: "db".into(),
        listen_port,
        destination: firemage_egress_policy::TunnelDestination::Tcp {
            host: target_host.into(),
            port: target,
        },
        allowed_ips: Vec::new(),
    };
    for host in ["localhost", "127.0.0.1"] {
        register(
            &manager,
            EgressPolicy {
                socks_listener: None,
                socks: Vec::new(),
                sources: Vec::new(),
                tunnels: vec![tunnel(host)],
                ..Default::default()
            },
        )
        .await;
        let mut stream = guest(listen_port).await;
        let mut byte = [0; 1];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte))
            .await
            .unwrap();
        assert!(matches!(read, Ok(0) | Err(_)), "{host}");
        manager.unregister("vm").await;
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn upstream_forwarding_keeps_the_private_address_guard() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let (upstream, connections) = counting_listener().await;
    let proxy = port();
    let rule = HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(UpstreamRoute::Inline {
            proxy: UpstreamProxy {
                ca_secret: None,
                udp: None,
                delegated_dns_hosts: firemage_egress_policy::DelegatedHosts::new(vec![
                    "example.com".into(),
                ])
                .unwrap(),
                dns: firemage_wire::DestinationDns::Proxy,
                url: format!("http://127.0.0.1:{upstream}"),
                username: None,
                password: None,
                ca_pem: None,
            },
        }),
        action: RuleAction::Allow,
        headers: Default::default(),
        signing: None,
        host: "*".into(),
        port: None,
        scheme: SchemeMatch::Http,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: Vec::new(),
        timeout_secs: None,
    };
    let policy = EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        http: Some(HttpProxy {
            port: proxy,
            rules: vec![rule],
            upstream_ca_pem: None,
        }),
        ..Default::default()
    };
    register(&manager, policy).await;
    let status = |host: &'static str| async move {
        let mut stream = guest(proxy).await;
        let request =
            format!("GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = [0; 12];
        stream.read_exact(&mut response).await.unwrap();
        String::from_utf8_lossy(&response[9..]).into_owned()
    };
    for host in [
        "127.0.0.1",
        "localhost",
        "LOCALHOST.",
        "api.localhost",
        "[::1]",
        "169.254.169.254",
    ] {
        assert_eq!(status(host).await, "403", "{host}");
    }
    assert_eq!(connections.load(Ordering::SeqCst), 0);
    // Only the host-delegated name is handed to the upstream to resolve.
    assert_eq!(status("unapproved.invalid").await, "403");
    assert_eq!(connections.load(Ordering::SeqCst), 0);
    status("example.com").await;
    assert_eq!(connections.load(Ordering::SeqCst), 1);
}
