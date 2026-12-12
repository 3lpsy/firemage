use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamRoute,
};
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use firemage_test_support::reserve_port;
use std::{net::Ipv4Addr, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket},
};

fn rule(origin: u16, path_prefix: &str, action: RuleAction) -> HttpRule {
    HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: action.is_allow().then_some(UpstreamRoute::Direct),
        action,
        headers: Default::default(),
        signing: None,
        host: "localhost".into(),
        port: Some(origin),
        scheme: SchemeMatch::Http,
        methods: Vec::new(),
        path_prefix: path_prefix.into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        timeout_secs: None,
    }
}

/// Answers 200 and reports each request line it received.
async fn origin() -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                tx.send(head.lines().next().unwrap().to_owned()).unwrap();
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
            });
        }
    });
    (port, rx)
}

async fn status(proxy: u16, origin: u16, path: &str) -> String {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect(format!("127.0.0.1:{proxy}").parse().unwrap())
        .await
        .unwrap();
    let request = format!(
        "POST http://localhost:{origin}{path} HTTP/1.1\r\nHost: localhost:{origin}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = [0; 12];
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stream.read_exact(&mut response),
    )
    .await
    .unwrap()
    .unwrap();
    String::from_utf8_lossy(&response[9..]).into_owned()
}

/// A registered proxy for guest 127.0.0.2 in front of a recording origin.
struct Served {
    _directory: tempfile::TempDir,
    _manager: EgressManager,
    proxy: u16,
    origin: u16,
    seen: tokio::sync::mpsc::UnboundedReceiver<String>,
}

async fn serve(rules: &[(&str, RuleAction)]) -> Served {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let (origin, seen) = origin().await;
    let proxy = reserve_port();
    let policy = EgressPolicy {
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
        http: Some(HttpProxy {
            port: proxy,
            rules: rules
                .iter()
                .map(|&(prefix, action)| rule(origin, prefix, action))
                .collect(),
            upstream_ca_pem: None,
        }),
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
    Served {
        _directory: directory,
        _manager: manager,
        proxy,
        origin,
        seen,
    }
}

#[tokio::test]
async fn deny_rules_hold_against_equivalent_path_spellings() {
    let rules = [
        ("/v1/releases", RuleAction::Allow),
        ("/v1/releases/delete", RuleAction::Deny),
        ("/v1/releases/private@tenant", RuleAction::Deny),
    ];
    let mut served = serve(&rules).await;
    let (proxy, origin, seen) = (served.proxy, served.origin, &mut served.seen);
    for path in [
        "/v1/releases/delete",
        "/v1/releases/%64elete",
        "/v1/releases//delete",
        "/v1/releases;x/delete",
        "/v1/releases/DELETE",
        "/v1/releases/%2564elete",
        "/v1/releasesX",
        "/v1/releases/private@tenant",
        "/v1/releases/private%40tenant",
        "/v1/releases/private%40tenant/child",
    ] {
        assert_eq!(status(proxy, origin, path).await, "403", "{path}");
    }
    // The upstream receives the canonical spelling that was checked.
    assert_eq!(
        status(proxy, origin, "/v1//releases/%31?q=%64").await,
        "200"
    );
    assert_eq!(
        seen.recv().await.unwrap(),
        "POST /v1/releases/1?q=%64 HTTP/1.1"
    );
    assert_eq!(
        status(proxy, origin, "/v1/releases/public%40tenant").await,
        "200"
    );
    assert_eq!(
        seen.recv().await.unwrap(),
        "POST /v1/releases/public%40tenant HTTP/1.1"
    );
    assert!(seen.try_recv().is_err());
}

#[tokio::test]
async fn escaped_slashes_reach_the_upstream_only_inside_the_rules() {
    let rules = [
        ("/npm", RuleAction::Allow),
        ("/narrow/a/b", RuleAction::Allow),
        ("/npm/private/admin", RuleAction::Deny),
    ];
    let mut served = serve(&rules).await;
    let (proxy, origin, seen) = (served.proxy, served.origin, &mut served.seen);
    for path in [
        "/npm/..%2F..%2Fadmin",
        "/npm/a%2F.%2Fb",
        "/npm/a%2F%2Fb",
        "/narrow/a%2Fb",
        "/npm/private%2Fadmin",
        "/npm/a%2F%5Cb",
        "/npm/a%2F%252Fb",
        "/npm/a%2F%00",
    ] {
        assert_eq!(status(proxy, origin, path).await, "403", "{path}");
    }
    // A scoped package's metadata path carries one escaped slash, forwarded upper-cased.
    assert_eq!(status(proxy, origin, "/npm/@scope%2fname").await, "200");
    assert_eq!(
        seen.recv().await.unwrap(),
        "POST /npm/@scope%2Fname HTTP/1.1"
    );
    assert!(seen.try_recv().is_err());
}
