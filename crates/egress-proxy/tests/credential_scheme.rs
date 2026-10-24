use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamRoute, ValueSource,
};
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{io::AsyncWriteExt, net::TcpListener};

#[tokio::test]
async fn any_scheme_rules_never_send_credentials_over_plain_http() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap().port();
    let contacted = Arc::new(AtomicUsize::new(0));
    let seen = contacted.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let proxy = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut rule = HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(UpstreamRoute::Direct),
        action: RuleAction::Allow,
        headers: Default::default(),
        signing: None,
        host: "localhost".into(),
        port: Some(origin),
        scheme: SchemeMatch::Any,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        timeout_secs: None,
    };
    rule.headers.insert(
        "Authorization".into(),
        ValueSource::Literal("Bearer x".into()),
    );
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
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{proxy}")).unwrap())
        .local_address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)))
        .build()
        .unwrap();
    let response = client
        .get(format!("http://localhost:{origin}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
    assert_eq!(contacted.load(Ordering::SeqCst), 0);
}
