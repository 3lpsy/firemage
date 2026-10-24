use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamRoute,
};
use firemage_egress_proxy::EgressManager;
use firemage_outbound::NoSecrets;
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Reads one Content-Length request and answers with the body size it received.
async fn counting_origin() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
                let length: u64 = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let received =
                    tokio::io::copy(&mut (&mut stream).take(length), &mut tokio::io::sink())
                        .await
                        .unwrap();
                let body = received.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn unsigned_rules_stream_bodies_past_the_signing_limit() {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new(directory.path()).await.unwrap();
    let origin = counting_origin().await;
    let proxy = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let rule = HttpRule {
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
        scheme: SchemeMatch::Http,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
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
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap();
    let size = 17 * 1024 * 1024;
    let response = client
        .post(format!("http://localhost:{origin}/upload"))
        .body(vec![7u8; size])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), size.to_string());
}
