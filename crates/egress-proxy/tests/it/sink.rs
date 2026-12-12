use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, TcpTunnel, ValueSource,
};
use firemage_egress_proxy::{EgressManager, EgressSink, ProxyEvent, ProxyKind};
use firemage_request_signing::SecretResolver;
use firemage_test_support::reserve_port;
use firemage_wire::Verdict;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket},
};

struct Secrets;
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        anyhow::ensure!(name == "api-key", "unknown secret");
        Ok(String::from("injected-secret-value").into())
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
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        self.0.lock().unwrap().clone()
    }
}
fn client(proxy: u16, guest: u8) -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{proxy}")).unwrap())
        .local_address(IpAddr::V4(Ipv4Addr::new(127, 0, 0, guest)))
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap()
}
async fn origin() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.unwrap());
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello")
                    .await
                    .unwrap();
            });
        }
    });
    port
}
async fn manager(
    recorder: Arc<Recorder>,
    guest: u8,
    policy: EgressPolicy,
) -> (EgressManager, tempfile::TempDir, u16) {
    let directory = tempfile::tempdir().unwrap();
    let manager = EgressManager::new_with_sink(directory.path(), recorder)
        .await
        .unwrap();
    let port = register(&manager, "vm-one", guest, policy).await.unwrap();
    (manager, directory, port)
}

async fn register(
    manager: &EgressManager,
    id: &str,
    guest: u8,
    mut policy: EgressPolicy,
) -> anyhow::Result<u16> {
    assert_eq!(policy.ports().len(), 1);
    for attempt in 0..8 {
        let listener = policy.ports()[0];
        match manager
            .register(
                id,
                Ipv4Addr::new(127, 0, 0, guest),
                Ipv4Addr::LOCALHOST,
                policy.clone(),
                Arc::new(Secrets),
            )
            .await
        {
            Ok(()) => return Ok(listener),
            Err(error)
                if attempt < 7
                    && error.chain().any(|cause| {
                        cause
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|error| error.kind() == std::io::ErrorKind::AddrInUse)
                    }) =>
            {
                // A parallel fixture may claim the ephemeral port before manager registration binds it.
                if let Some(http) = &mut policy.http {
                    http.port = reserve_port();
                } else {
                    policy.tunnels[0].listen_port = reserve_port();
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("the final registration attempt returns its result")
}

#[tokio::test]
async fn http_events_carry_redacted_headers_status_bytes_and_reasons() {
    let origin = origin().await;
    let proxy = reserve_port();
    let mut rule = HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(firemage_egress_policy::UpstreamRoute::Direct),
        host: "localhost".into(),
        port: Some(origin),
        scheme: SchemeMatch::Http,
        action: RuleAction::Allow,
        methods: vec!["GET".into()],
        path_prefix: "/allowed".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        headers: BTreeMap::new(),
        signing: None,
        timeout_secs: None,
    };
    rule.headers.insert(
        "Authorization".into(),
        ValueSource::Secret {
            secret: "api-key".into(),
            prefix: "Bearer ".into(),
        },
    );
    let recorder = Arc::new(Recorder::default());
    let (_manager, _dir, proxy) = manager(
        recorder.clone(),
        2,
        EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            http: Some(HttpProxy {
                port: proxy,
                rules: vec![rule],
                upstream_ca_pem: None,
            }),
            ..Default::default()
        },
    )
    .await;
    let client = client(proxy, 2);
    let base = format!("http://localhost:{origin}");
    let ok = client
        .get(format!("{base}/allowed/items?token=abc&limit=5"))
        .header("X-Trace", "trace-1")
        .header("Authorization", "guest-token")
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    assert_eq!(ok.text().await.unwrap(), "hello");
    assert_eq!(
        client
            .post(format!("{base}/allowed"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("{base}/other"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .get(format!("http://localhost:{}/allowed", reserve_port()))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let events = recorder.wait(4).await;
    assert_eq!(events.len(), 4, "{events:?}");
    let allowed = &events[0];
    assert_eq!(
        (allowed.kind.clone(), allowed.verdict),
        (ProxyKind::Http, Verdict::Allowed)
    );
    assert_eq!(allowed.status, Some(200));
    assert_eq!(
        allowed.detail.as_ref().unwrap()["upstream"]["mode"],
        "direct"
    );
    assert_eq!(allowed.path.as_deref(), Some("/allowed/items?token&limit"));
    assert_eq!(allowed.bytes_in, 5);
    assert!(
        allowed
            .rule
            .as_deref()
            .unwrap()
            .starts_with("allow http://localhost:")
    );
    let headers = allowed.headers.as_ref().unwrap();
    assert_eq!(headers["authorization"], "<redacted>");
    assert_eq!(headers["x-trace"], "trace-1");
    let dump = format!("{events:?}");
    assert!(
        !dump.contains("injected-secret-value")
            && !dump.contains("guest-token")
            && !dump.contains("abc&")
    );
    assert_eq!(events[1].verdict, Verdict::Denied);
    assert_eq!(
        events[1].reason.as_deref(),
        Some("request denied by VM policy")
    );
    assert_eq!(events[2].verdict, Verdict::Denied);
    assert_eq!(
        events[3].verdict,
        Verdict::Denied,
        "unknown host is a policy denial"
    );
    assert_eq!(events[3].method.as_deref(), Some("GET"));
}

#[tokio::test]
async fn upstream_refusal_is_failed_connect_denial_has_reason_and_noop_manager_emits_nothing() {
    let proxy = reserve_port();
    let dead = reserve_port();
    let rule = HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: Some(firemage_egress_policy::UpstreamRoute::Direct),
        host: "localhost".into(),
        port: Some(dead),
        scheme: SchemeMatch::Http,
        action: RuleAction::Allow,
        methods: vec![],
        path_prefix: "/".into(),
        allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
        headers: BTreeMap::new(),
        signing: None,
        timeout_secs: None,
    };
    let recorder = Arc::new(Recorder::default());
    let (_manager, _dir, proxy) = manager(
        recorder.clone(),
        3,
        EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            http: Some(HttpProxy {
                port: proxy,
                rules: vec![rule],
                upstream_ca_pem: None,
            }),
            ..Default::default()
        },
    )
    .await;
    let guest = client(proxy, 3);
    assert_eq!(
        guest
            .get(format!("http://localhost:{dead}/x"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let connect = guest.get(format!("https://localhost:{dead}/")).send().await;
    assert!(
        connect.is_err(),
        "CONNECT to a host without an https rule is refused"
    );
    let events = recorder.wait(2).await;
    assert_eq!(events[0].verdict, Verdict::Failed, "{events:?}");
    assert_eq!(events[1].kind, ProxyKind::Connect);
    assert_eq!(events[1].verdict, Verdict::Denied);
    assert_eq!(
        events[1].reason.as_deref(),
        Some("CONNECT destination denied")
    );
    // A manager built with `new` has a no-op sink: identical traffic, no events anywhere.
    let directory = tempfile::tempdir().unwrap();
    let silent = EgressManager::new(directory.path()).await.unwrap();
    let other = reserve_port();
    let other = register(
        &silent,
        "vm-two",
        4,
        EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            http: Some(HttpProxy {
                port: other,
                rules: vec![],
                upstream_ca_pem: None,
            }),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let quiet = client(other, 4);
    assert_eq!(
        quiet
            .get("http://localhost:1/")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(recorder.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn tunnel_events_count_both_directions_and_survive_client_abort() {
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = echo.accept().await {
            tokio::spawn(async move {
                let mut buffer = [0u8; 1024];
                while let Ok(n) = stream.read(&mut buffer).await {
                    if n == 0 || stream.write_all(&buffer[..n]).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let listen = target;
    let recorder = Arc::new(Recorder::default());
    let (_manager, _dir, listen) = manager(
        recorder.clone(),
        5,
        EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            tunnels: vec![TcpTunnel {
                origin: None,
                connection: None,
                upstream: Some(firemage_egress_policy::UpstreamRoute::Direct),
                name: "echo".into(),
                listen_port: listen,
                destination: firemage_egress_policy::TunnelDestination::Tcp {
                    host: "127.0.0.1".into(),
                    port: target,
                },
                allowed_ips: vec!["127.0.0.0/8".parse().unwrap()],
            }],
            ..Default::default()
        },
    )
    .await;
    assert_ne!(
        listen, target,
        "occupied origin port must not be reused for the tunnel listener"
    );
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.5:0".parse().unwrap()).unwrap();
    let mut stream = socket
        .connect(format!("127.0.0.1:{listen}").parse().unwrap())
        .await
        .unwrap();
    stream.write_all(b"ping-ping").await.unwrap();
    let mut reply = [0u8; 9];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"ping-ping");
    drop(stream);
    let events = recorder.wait(1).await;
    let event = &events[0];
    assert_eq!(
        event.kind,
        ProxyKind::Tunnel {
            name: "echo".into(),
            target: ("127.0.0.1".into(), target)
        }
    );
    assert_eq!(event.verdict, Verdict::Allowed);
    assert_eq!((event.bytes_out, event.bytes_in), (9, 9));
    assert_eq!(event.rule.as_deref(), Some("echo"));
}
