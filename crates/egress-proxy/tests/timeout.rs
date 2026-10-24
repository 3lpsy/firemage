use firemage_egress_policy::{EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch};
use firemage_egress_proxy::{EgressManager, EgressSink, ProxyEvent};
use firemage_request_signing::SecretResolver;
use firemage_wire::Verdict;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

struct Secrets;
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(&self, _name: &str) -> anyhow::Result<String> {
        anyhow::bail!("no secrets")
    }
}
#[derive(Default)]
struct Recorder(Mutex<Vec<ProxyEvent>>);
impl EgressSink for Recorder {
    fn emit(&self, event: ProxyEvent) {
        self.0.lock().unwrap().push(event);
    }
}
impl Recorder {
    async fn wait(&self, count: usize) -> Vec<ProxyEvent> {
        for _ in 0..100 {
            if self.0.lock().unwrap().len() >= count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.0.lock().unwrap().clone()
    }
}
fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
fn client(proxy: u16, guest: u8) -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{proxy}")).unwrap())
        .local_address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, guest)))
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
}
/// An origin that reads the request headers, waits `delay`, then answers `ok`.
async fn slow_origin(delay: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.unwrap());
                }
                tokio::time::sleep(delay).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await;
            });
        }
    });
    port
}
fn rule(port: u16, timeout_secs: Option<u32>) -> HttpRule {
    HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(firemage_egress_policy::UpstreamRoute::Direct),
        host: "localhost".into(),
        port: Some(port),
        scheme: SchemeMatch::Http,
        action: RuleAction::Allow,
        methods: vec![],
        path_prefix: "/".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        headers: BTreeMap::new(),
        signing: None,
        timeout_secs,
    }
}
async fn manager(
    recorder: Arc<Recorder>,
    guest: u8,
    proxy: u16,
    rule: HttpRule,
) -> (EgressManager, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new_with_sink(directory.path(), recorder)
        .await
        .unwrap();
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
            "vm-one",
            Ipv4Addr::new(127, 0, 0, guest),
            Ipv4Addr::LOCALHOST,
            policy,
            Arc::new(Secrets),
        )
        .await
        .unwrap();
    (manager, directory)
}

#[tokio::test]
async fn slow_upstream_headers_answer_504_with_a_failed_row() {
    let origin = slow_origin(Duration::from_secs(3)).await;
    let proxy = port();
    let recorder = Arc::new(Recorder::default());
    let (_manager, _dir) = manager(recorder.clone(), 4, proxy, rule(origin, Some(1))).await;
    let response = client(proxy, 4)
        .get(format!("http://localhost:{origin}/slow"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 504);
    assert_eq!(
        response.text().await.unwrap(),
        "Upstream response timed out\n"
    );
    let events = recorder.wait(1).await;
    assert_eq!(events[0].verdict, Verdict::Failed);
    assert_eq!(
        events[0].reason.as_deref(),
        Some("upstream response timed out after 1s")
    );
    assert!(events[0].status.is_none() && events[0].rule.is_some());
}

#[tokio::test]
async fn upstream_headers_inside_the_budget_pass_through() {
    let origin = slow_origin(Duration::from_secs(1)).await;
    let proxy = port();
    let recorder = Arc::new(Recorder::default());
    let (_manager, _dir) = manager(recorder.clone(), 5, proxy, rule(origin, Some(3))).await;
    let response = client(proxy, 5)
        .get(format!("http://localhost:{origin}/fast"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    let events = recorder.wait(1).await;
    assert_eq!(events[0].verdict, Verdict::Allowed);
    assert_eq!(events[0].status, Some(200));
}
