use super::*;
use firemage_socks_protocol::{
    Address, Command, client_handshake, decode_datagram, encode_datagram,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream, UdpSocket},
    time::{Duration, timeout},
};

#[derive(Default)]
struct Grants {
    fail_initial: bool,
    fail_narrow: bool,
    active: Mutex<BTreeMap<String, u16>>,
    ports: Mutex<Vec<u16>>,
}
impl SocksUdpGrants for Grants {
    fn set<'a>(
        &'a self,
        _vm: &'a str,
        key: &'a str,
        _socket: Arc<UdpSocket>,
        port: u16,
    ) -> GrantFuture<'a> {
        Box::pin(async move {
            anyhow::ensure!(
                !(port == 0 && self.fail_initial || port != 0 && self.fail_narrow),
                "fixture grant installation failed"
            );
            self.active.lock().unwrap().insert(key.into(), port);
            self.ports.lock().unwrap().push(port);
            Ok(())
        })
    }
    fn revoke<'a>(&'a self, _vm: &'a str, key: &'a str) -> GrantFuture<'a> {
        Box::pin(async move {
            self.active.lock().unwrap().remove(key);
            Ok(())
        })
    }
}
fn policy(port: u16, target: u16, transport: &str) -> firemage_egress_policy::EgressPolicy {
    let mut policy:firemage_egress_policy::EgressPolicy=serde_json::from_value(serde_json::json!({"socks":[{"transport":transport,"destination":{"kind":"network","cidr":"127.0.0.1/32"},"ports":{"first":target,"last":target},"connection":{"route":{"mode":"direct"}}}]})).unwrap();
    policy.socks_listener = Some(
        serde_json::from_value(
            serde_json::json!({"port":port,"tcp":transport=="tcp","udp":transport=="udp"}),
        )
        .unwrap(),
    );
    policy.socks[0].upstream = Some(firemage_egress_policy::UpstreamRoute::Direct);
    policy
}
async fn client(port: u16) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.2:0".parse().unwrap()).unwrap();
    socket
        .connect((std::net::Ipv4Addr::LOCALHOST, port).into())
        .await
        .unwrap()
}
async fn manager(
    policy: firemage_egress_policy::EgressPolicy,
    grants: Arc<Grants>,
) -> (tempfile::TempDir, crate::EgressManager) {
    manager_with_sink(policy, grants, Arc::new(crate::NoopSink)).await
}
#[derive(Default)]
struct Recorder(Mutex<Vec<crate::ProxyEvent>>);
impl crate::EgressSink for Recorder {
    fn emit(&self, event: crate::ProxyEvent) {
        self.0.lock().unwrap().push(event);
    }
}
fn origin(index: usize) -> firemage_egress_policy::RuleOrigin {
    firemage_egress_policy::RuleOrigin {
        policy: firemage_egress_policy::PolicyRevision {
            id: "policy-fixture".into(),
            revision: 7,
        },
        index,
    }
}
fn denied_rule(transport: &str) -> firemage_egress_policy::SocksRule {
    let mut rule:firemage_egress_policy::SocksRule=serde_json::from_value(serde_json::json!({"action":"deny","transport":transport,"destination":{"kind":"network","cidr":"127.0.0.3/32"},"ports":{"first":9,"last":9}})).unwrap();
    rule.origin = Some(origin(1));
    rule
}
async fn manager_with_sink(
    policy: firemage_egress_policy::EgressPolicy,
    grants: Arc<Grants>,
    sink: Arc<dyn crate::EgressSink>,
) -> (tempfile::TempDir, crate::EgressManager) {
    let dir = tempfile::tempdir().unwrap();
    let manager = crate::EgressManager::new_with_sink(dir.path(), sink)
        .await
        .unwrap()
        .with_socks_udp_grants(grants)
        .unwrap();
    manager
        .register(
            "fixture",
            "127.0.0.2".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            policy,
            Arc::new(firemage_outbound::NoSecrets),
        )
        .await
        .unwrap();
    (dir, manager)
}
async fn port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn tcp_endpoint_authorizes_destination_and_revokes_existing_stream() {
    let destination = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = destination.local_addr().unwrap();
    let echo = tokio::spawn(async move {
        let (mut stream, _) = destination.accept().await.unwrap();
        let (mut read, mut write) = stream.split();
        let _ = tokio::io::copy(&mut read, &mut write).await;
    });
    let port = port().await;
    let mut definition = policy(port, target.port(), "tcp");
    definition.socks.push(denied_rule("tcp"));
    let recorder = Arc::new(Recorder::default());
    let (_dir, manager) =
        manager_with_sink(definition, Arc::new(Grants::default()), recorder.clone()).await;
    let mut guest = client(port).await;
    client_handshake(&mut guest, Command::Connect, &Address::Ip(target), None)
        .await
        .unwrap();
    guest.write_all(b"echo").await.unwrap();
    let mut bytes = [0; 4];
    guest.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"echo");
    let mut denied = client(port).await;
    assert!(
        client_handshake(
            &mut denied,
            Command::Connect,
            &Address::Ip("127.0.0.3:9".parse().unwrap()),
            None
        )
        .await
        .is_err()
    );
    let mut disabled_udp = client(port).await;
    assert!(
        client_handshake(
            &mut disabled_udp,
            Command::UdpAssociate,
            &Address::Ip("0.0.0.0:0".parse().unwrap()),
            None
        )
        .await
        .is_err()
    );
    manager.unregister("fixture").await;
    assert_eq!(
        timeout(Duration::from_secs(2), guest.read(&mut bytes))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    echo.await.unwrap();
    let events = recorder.0.lock().unwrap().clone();
    let denied = events
        .iter()
        .find(|event| {
            event.verdict == firemage_wire::Verdict::Denied
                && event.host.as_deref() == Some("127.0.0.3")
        })
        .unwrap();
    assert_eq!(denied.reason.as_deref(), Some("SOCKS destination denied"));
    assert_eq!(
        denied.detail.as_ref().unwrap()["origin"],
        serde_json::json!(origin(1))
    );
    assert!(denied.detail.as_ref().unwrap()["route"].is_null());
    assert!(events.iter().any(|event| {
        event.kind
            == crate::ProxyKind::Socks {
                transport: firemage_egress_policy::SocksTransport::Udp,
            }
            && event.verdict == firemage_wire::Verdict::Denied
    }));
    manager.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn udp_association_pins_first_valid_client_and_retires_after_control_close() {
    let destination = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let target = destination.local_addr().unwrap();
    let echo = tokio::spawn(async move {
        let mut bytes = [0; 1024];
        loop {
            let (size, peer) = destination.recv_from(&mut bytes).await.unwrap();
            destination.send_to(&bytes[..size], peer).await.unwrap();
        }
    });
    let port = port().await;
    let grants = Arc::new(Grants::default());
    let mut definition = policy(port, target.port(), "udp");
    definition.socks.push(denied_rule("udp"));
    let unavailable = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy:firemage_egress_policy::UpstreamProxy=serde_json::from_value(serde_json::json!({"url":format!("socks5://{}",unavailable.local_addr().unwrap()),"udp":{},"username":"sensitive-user","password":{"secret":"sensitive-secret"}})).unwrap();
    let mut failed = definition.socks[0].clone();
    failed.destination = firemage_egress_policy::SocksDestination::Network {
        cidr: "127.0.0.4/32".parse().unwrap(),
    };
    failed.connection = Some(firemage_wire::OutboundConnection {
        route: firemage_wire::OutboundRoute::Proxy {
            proxy: "fixture-proxy".into(),
        },
        dns: None,
    });
    failed.upstream = Some(firemage_egress_policy::UpstreamRoute::Inline { proxy });
    failed.origin = Some(origin(2));
    definition.socks.push(failed);
    let recorder = Arc::new(Recorder::default());
    let (_dir, manager) = manager_with_sink(definition, grants.clone(), recorder.clone()).await;
    assert!(manager.socks_udp_startup_hold_secs() > 0);
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::time::resume();
    let mut control = client(port).await;
    let relay = client_handshake(
        &mut control,
        Command::UdpAssociate,
        &Address::Ip("0.0.0.0:0".parse().unwrap()),
        None,
    )
    .await
    .unwrap();
    let Address::Ip(relay) = relay else {
        panic!("relay IP required");
    };
    assert_eq!(grants.ports.lock().unwrap()[0], 0);
    let guest = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    let denied = encode_datagram(&Address::Ip("127.0.0.3:9".parse().unwrap()), b"denied").unwrap();
    guest.send_to(&denied, relay).await.unwrap();
    let failed = encode_datagram(
        &Address::Ip(std::net::SocketAddr::new(
            "127.0.0.4".parse().unwrap(),
            target.port(),
        )),
        b"failed",
    )
    .unwrap();
    guest.send_to(&failed, relay).await.unwrap();
    let payload = encode_datagram(&Address::Ip(target), b"payload").unwrap();
    guest.send_to(&payload, relay).await.unwrap();
    let mut bytes = [0; 1024];
    let (size, _) = timeout(Duration::from_secs(2), guest.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let (address, body) = decode_datagram(&bytes[..size]).unwrap();
    assert_eq!(address, Address::Ip(target));
    assert_eq!(body, b"payload");
    assert_eq!(
        *grants.ports.lock().unwrap().last().unwrap(),
        guest.local_addr().unwrap().port()
    );
    {
        let events = recorder.0.lock().unwrap();
        let denied = events
            .iter()
            .find(|event| event.verdict == firemage_wire::Verdict::Denied)
            .unwrap();
        assert_eq!(
            denied.detail.as_ref().unwrap()["origin"],
            serde_json::json!(origin(1))
        );
        let failed = events
            .iter()
            .find(|event| event.verdict == firemage_wire::Verdict::Failed)
            .unwrap();
        assert_eq!(
            failed.detail.as_ref().unwrap()["origin"],
            serde_json::json!(origin(2))
        );
        assert_eq!(
            failed.reason.as_deref(),
            Some("SOCKS UDP destination unavailable")
        );
        assert!(!format!("{events:?}").contains("sensitive"));
    }
    for _ in 0..24 {
        guest.send_to(&denied, relay).await.unwrap();
    }
    guest.send_to(&payload, relay).await.unwrap();
    timeout(Duration::from_secs(2), guest.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        recorder
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|event| matches!(
                event.verdict,
                firemage_wire::Verdict::Denied | firemage_wire::Verdict::Failed
            ))
            .count(),
        16
    );
    let wrong_port = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    wrong_port.send_to(&payload, relay).await.unwrap();
    assert!(
        timeout(Duration::from_millis(100), wrong_port.recv_from(&mut bytes))
            .await
            .is_err()
    );
    let wrong_guest = UdpSocket::bind("127.0.0.3:0").await.unwrap();
    wrong_guest.send_to(&payload, relay).await.unwrap();
    assert!(
        timeout(
            Duration::from_millis(100),
            wrong_guest.recv_from(&mut bytes)
        )
        .await
        .is_err()
    );
    drop(control);
    manager.unregister("fixture").await;
    assert!(grants.active.lock().unwrap().is_empty());
    assert!(
        UdpSocket::bind(relay).await.is_err(),
        "retired gateway remains quarantined"
    );
    manager.shutdown().await;
    echo.abort();
    let _ = echo.await;
}

#[tokio::test(start_paused = true)]
async fn one_udp_association_keeps_direct_and_proxy_name_flows_separate() {
    use firemage_socks_protocol::{Reply, read_greeting, read_request, write_reply};
    let direct = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let direct_address = direct.local_addr().unwrap();
    let echo = tokio::spawn(async move {
        let mut bytes = [0; 1024];
        loop {
            let (size, peer) = direct.recv_from(&mut bytes).await.unwrap();
            direct.send_to(&bytes[..size], peer).await.unwrap();
        }
    });
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = proxy.local_addr().unwrap();
    let proxy_task = tokio::spawn(async move {
        let mut associations = tokio::task::JoinSet::new();
        for _ in 0..2 {
            let (mut control, _) = proxy.accept().await.unwrap();
            associations.spawn(async move {
                assert_eq!(read_greeting(&mut control).await.unwrap(), [0]);
                control.write_all(&[5, 0]).await.unwrap();
                assert_eq!(
                    read_request(&mut control).await.unwrap().command,
                    Command::UdpAssociate
                );
                let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                write_reply(
                    &mut control,
                    &Reply {
                        code: 0,
                        bound: Address::Ip(relay.local_addr().unwrap()),
                    },
                )
                .await
                .unwrap();
                let mut bytes = [0; 1024];
                let (size, peer) = relay.recv_from(&mut bytes).await.unwrap();
                let (destination, payload) = decode_datagram(&bytes[..size]).unwrap();
                let Address::Domain { host, port } = destination else {
                    panic!("proxy DNS must receive name");
                };
                assert!(host == "one.example" || host == "two.example");
                relay
                    .send_to(
                        &encode_datagram(
                            &Address::Ip(std::net::SocketAddr::new(
                                "203.0.113.5".parse().unwrap(),
                                port,
                            )),
                            payload,
                        )
                        .unwrap(),
                        peer,
                    )
                    .await
                    .unwrap();
                let _ = control.read(&mut [0; 1]).await;
                host
            });
        }
        let mut names = Vec::new();
        while let Some(result) = associations.join_next().await {
            names.push(result.unwrap());
        }
        names.sort();
        names
    });
    let port = port().await;
    let mut definition = policy(port, direct_address.port(), "udp");
    let mut proxy: firemage_egress_policy::UpstreamProxy = serde_json::from_value(
        serde_json::json!({"url":format!("socks5://{proxy_address}"),"dns":"proxy","udp":{}}),
    )
    .unwrap();
    proxy.delegated_dns_hosts = firemage_egress_policy::DelegatedHosts::new(vec![
        "one.example".into(),
        "two.example".into(),
    ])
    .unwrap();
    let mut rule:firemage_egress_policy::SocksRule=serde_json::from_value(serde_json::json!({"transport":"udp","destination":{"kind":"host","host":"*.example"},"ports":{"first":443,"last":443},"connection":{"route":{"mode":"proxy","proxy":"fixture"},"dns":"proxy"}})).unwrap();
    rule.upstream = Some(firemage_egress_policy::UpstreamRoute::Inline { proxy });
    definition.socks.push(rule);
    let (_dir, manager) = manager(definition, Arc::new(Grants::default())).await;
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::time::resume();
    let mut control = client(port).await;
    let relay = client_handshake(
        &mut control,
        Command::UdpAssociate,
        &Address::Ip("0.0.0.0:0".parse().unwrap()),
        None,
    )
    .await
    .unwrap();
    let Address::Ip(relay) = relay else { panic!() };
    let guest = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    for destination in [
        Address::Ip(direct_address),
        Address::Domain {
            host: "one.example".into(),
            port: 443,
        },
        Address::Domain {
            host: "two.example".into(),
            port: 443,
        },
    ] {
        guest
            .send_to(&encode_datagram(&destination, b"route").unwrap(), relay)
            .await
            .unwrap();
        let mut bytes = [0; 1024];
        let (size, _) = timeout(Duration::from_secs(2), guest.recv_from(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        let (actual, payload) = decode_datagram(&bytes[..size]).unwrap();
        assert_eq!(actual, destination);
        assert_eq!(payload, b"route");
    }
    manager.unregister("fixture").await;
    drop(control);
    assert_eq!(
        timeout(Duration::from_secs(2), proxy_task)
            .await
            .unwrap()
            .unwrap(),
        ["one.example", "two.example"]
    );
    manager.shutdown().await;
    echo.abort();
    let _ = echo.await;
}

#[tokio::test(start_paused = true)]
async fn udp_grant_failures_close_control_and_never_forward_payloads() {
    let destination = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let target = destination.local_addr().unwrap();
    let initial_port = port().await;
    let initial = Arc::new(Grants {
        fail_initial: true,
        ..Default::default()
    });
    let (_first_dir, first) =
        manager(policy(initial_port, target.port(), "udp"), initial.clone()).await;
    let narrow_port = port().await;
    let narrow = Arc::new(Grants {
        fail_narrow: true,
        ..Default::default()
    });
    let (_second_dir, second) =
        manager(policy(narrow_port, target.port(), "udp"), narrow.clone()).await;
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::time::resume();
    let mut rejected = client(initial_port).await;
    assert!(
        client_handshake(
            &mut rejected,
            Command::UdpAssociate,
            &Address::Ip("0.0.0.0:0".parse().unwrap()),
            None
        )
        .await
        .is_err()
    );
    assert!(initial.active.lock().unwrap().is_empty());
    let mut control = client(narrow_port).await;
    let relay = client_handshake(
        &mut control,
        Command::UdpAssociate,
        &Address::Ip("0.0.0.0:0".parse().unwrap()),
        None,
    )
    .await
    .unwrap();
    let Address::Ip(relay) = relay else {
        panic!("relay IP required")
    };
    let guest = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    let packet = encode_datagram(&Address::Ip(target), b"must-not-forward").unwrap();
    guest.send_to(&packet, relay).await.unwrap();
    let mut bytes = [0; 64];
    assert_eq!(
        timeout(Duration::from_secs(2), control.read(&mut bytes))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert!(narrow.active.lock().unwrap().is_empty());
    assert!(
        timeout(
            Duration::from_millis(100),
            destination.recv_from(&mut bytes)
        )
        .await
        .is_err()
    );
    assert!(
        UdpSocket::bind(relay).await.is_err(),
        "failed admission must quarantine the gateway"
    );
    first.shutdown().await;
    second.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn tcp_idle_deadline_tracks_both_directions_and_closes_both_peers() {
    let (mut guest, inbound) = tokio::io::duplex(64);
    let (outbound, mut origin) = tokio::io::duplex(64);
    let limits = firemage_egress_policy::SocksLimits {
        idle_secs: 10,
        ..Default::default()
    };
    let relay = tokio::spawn(async move { super::relay::relay(inbound, outbound, &limits).await });
    guest.write_all(b"g").await.unwrap();
    assert_eq!(origin.read_u8().await.unwrap(), b'g');
    tokio::time::advance(Duration::from_secs(9)).await;
    origin.write_all(b"o").await.unwrap();
    assert_eq!(guest.read_u8().await.unwrap(), b'o');
    tokio::time::advance(Duration::from_secs(9)).await;
    tokio::task::yield_now().await;
    assert!(
        !relay.is_finished(),
        "return traffic must reset the idle deadline"
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    let error = relay.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("idle limit"), "{error}");
    assert_eq!(guest.read(&mut [0]).await.unwrap(), 0);
    assert_eq!(origin.read(&mut [0]).await.unwrap(), 0);
}

#[tokio::test(start_paused = true)]
async fn explicit_udp_tuple_and_budgets_survive_idle_cleanup() {
    let destination = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let target = destination.local_addr().unwrap();
    let excess = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = port().await;
    let grants = Arc::new(Grants::default());
    let mut definition = policy(port, target.port(), "udp");
    let mut second_rule = definition.socks[0].clone();
    second_rule.ports.first = excess.local_addr().unwrap().port();
    second_rule.ports.last = second_rule.ports.first;
    definition.socks.push(second_rule);
    let limits = &mut definition.socks_listener.as_mut().unwrap().limits;
    limits.associations = 1;
    limits.flows_per_association = 1;
    limits.idle_secs = 10;
    let (_dir, manager) = manager(definition, grants.clone()).await;
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::time::resume();
    let guest = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    let requested = Address::Ip(guest.local_addr().unwrap());

    for address in [
        Address::Ip("127.0.0.3:12345".parse().unwrap()),
        Address::Domain {
            host: "localhost".into(),
            port: 12345,
        },
    ] {
        let mut rejected = client(port).await;
        assert!(
            client_handshake(&mut rejected, Command::UdpAssociate, &address, None)
                .await
                .is_err()
        );
        assert!(grants.active.lock().unwrap().is_empty());
    }
    let mut control = client(port).await;
    let relay = client_handshake(&mut control, Command::UdpAssociate, &requested, None)
        .await
        .unwrap();
    let Address::Ip(relay) = relay else {
        panic!("relay address required")
    };
    assert_eq!(
        &*grants.ports.lock().unwrap(),
        &[guest.local_addr().unwrap().port()]
    );
    let mut rejected = client(port).await;
    assert!(
        client_handshake(&mut rejected, Command::UdpAssociate, &requested, None)
            .await
            .is_err()
    );
    assert_eq!(grants.active.lock().unwrap().len(), 1);

    let packet = encode_datagram(&Address::Ip(target), b"authorized").unwrap();
    let wrong = UdpSocket::bind("127.0.0.2:0").await.unwrap();
    wrong.send_to(&packet, relay).await.unwrap();
    let mut bytes = [0; 128];
    assert!(
        timeout(
            Duration::from_millis(100),
            destination.recv_from(&mut bytes)
        )
        .await
        .is_err()
    );
    guest.send_to(&packet, relay).await.unwrap();
    let (length, child) = timeout(Duration::from_secs(2), destination.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&bytes[..length], b"authorized");
    destination.send_to(b"reply", child).await.unwrap();
    let (length, _) = timeout(Duration::from_secs(2), guest.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        decode_datagram(&bytes[..length]).unwrap(),
        (Address::Ip(target), b"reply".as_slice())
    );

    // A second authorized destination still cannot exceed this association's child budget.
    let overflow =
        encode_datagram(&Address::Ip(excess.local_addr().unwrap()), b"overflow").unwrap();
    guest.send_to(&overflow, relay).await.unwrap();
    assert!(
        timeout(Duration::from_millis(100), excess.recv_from(&mut bytes))
            .await
            .is_err()
    );
    guest.send_to(&packet, relay).await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(2), destination.recv_from(&mut bytes))
            .await
            .unwrap()
            .unwrap()
            .1,
        child
    );

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    tokio::time::resume();
    assert_eq!(
        timeout(Duration::from_secs(2), control.read(&mut bytes))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert!(grants.active.lock().unwrap().is_empty());
    assert!(
        UdpSocket::bind(relay).await.is_err(),
        "expired relay remains quarantined"
    );
    assert!(
        UdpSocket::bind(child).await.is_err(),
        "expired child remains quarantined"
    );
    destination.send_to(b"late", child).await.unwrap();
    assert!(
        timeout(Duration::from_millis(100), guest.recv_from(&mut bytes))
            .await
            .is_err()
    );

    // Idle cleanup releases association capacity without reusing the old UDP tuple.
    let mut replacement = client(port).await;
    let fresh = client_handshake(&mut replacement, Command::UdpAssociate, &requested, None)
        .await
        .unwrap();
    assert_ne!(fresh, Address::Ip(relay));
    assert_eq!(grants.active.lock().unwrap().len(), 1);
    manager.unregister("fixture").await;
    assert!(grants.active.lock().unwrap().is_empty());
    manager.shutdown().await;
}
