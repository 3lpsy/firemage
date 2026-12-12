use crate::Runtime;
use firemage_egress_proxy::{BrokerConnection, BrokerHandler, BrokerRoute};
use firemage_test_support::{STEP_TIMEOUT, reserve_port};
use firemage_wire::{EgressPolicy, NetworkSpec, VmAction, VmSpec};
use serde_json::json;
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpSocket, TcpStream},
    process::Child,
};

struct Fixture {
    runtime: Runtime,
    vms: Vec<firemage_orm::vms::Model>,
    children: Vec<Child>,
    echo: tokio::task::JoinHandle<()>,
    listen: u16,
    broker: u16,
    _directory: tempfile::TempDir,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.echo.abort();
    }
}
impl Fixture {
    async fn recover(&self) {
        self.runtime.recover_egress().await.unwrap();
        for vm in &self.vms {
            let current = firemage_queries::vm(&self.runtime.db, &vm.owner_id, &vm.id)
                .await
                .unwrap();
            assert!(
                current.error.is_none(),
                "recovery of {}: {:?}",
                vm.id,
                current.error
            );
            assert_eq!(current.state, "running", "recovery of {}", vm.id);
            assert!(
                self.runtime.is_egress_active(&vm.id).await,
                "no egress for {}",
                vm.id
            );
        }
    }
}
struct Echo;
impl BrokerHandler for Echo {
    fn serve(&self, connection: BrokerConnection) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            let (mut read, mut write) = connection.stream.into_split();
            tokio::select! {
                _ = connection.cancel.cancelled() => {},
                _ = tokio::io::copy(&mut read, &mut write) => {},
            }
        })
    }
}
async fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    runtime.routing_admission_fixture = true;
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = origin.local_addr().unwrap().port();
    let echo = tokio::spawn(async move {
        while let Ok((stream, _)) = origin.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.into_split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    let (listen, broker) = (reserve_port(), reserve_port());
    assert_ne!(listen, broker);
    let policy: EgressPolicy = serde_json::from_value(json!({"tunnels":[{
        "name":"echo", "listen_port":listen,"target_host":"127.0.0.1","target_port":destination,
        "allowed_ips":["127.0.0.0/8"],"connection":{"route":{"mode":"direct"}}
    }]}))
    .unwrap();
    let mut vms = Vec::new();
    let mut children = Vec::new();
    for index in 0..2 {
        let name = format!("owner-{index}");
        let owner = firemage_queries::add_user(&runtime.db, name.clone(), None, false, None)
            .await
            .unwrap()
            .id;
        let network = firemage_queries::insert_network(&runtime.db, &owner, &name,
            json!({"name":name,"subnet":"127.0.0.0/8","gateway":"127.0.0.1","policy":{"mode":"firemage-only"}}).to_string()).await.unwrap();
        let spec: VmSpec = serde_json::from_value(json!({"name":name,"security":{"mode":"trusted"},"network":{
            "network":network.id,"address":format!("127.0.0.{}",20+index),"mac":format!("02:00:00:00:00:{:02x}",20+index)
        },"egress":policy})).unwrap();
        let socket = directory.path().join(format!("{name}.sock"));
        let row = firemage_queries::insert_vm(
            &runtime.db,
            &owner,
            &name,
            serde_json::to_string(&spec).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let config = directory.path().join(format!("{name}-vmm.json"));
        std::fs::write(&config, serde_json::to_vec(&json!({"network-interfaces":[{
            "iface_id":"eth0", "host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
            "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()
        }]})).unwrap()).unwrap();
        let child = crate::vmm_fixture::spawn(&socket, &config).await;
        let pid = child.id().unwrap() as i32;
        firemage_queries::set_process(
            &runtime.db,
            &row.id,
            pid,
            firemage_runtime_process::identity(pid).unwrap(),
        )
        .await
        .unwrap();
        let row = firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap();
        let row = firemage_queries::set_vm_state(&runtime.db, row, "running", None, Some(pid))
            .await
            .unwrap();
        let net: NetworkSpec = serde_json::from_str(&network.spec).unwrap();
        runtime
            .egress()
            .await
            .unwrap()
            .replace_brokers(
                &row.id,
                net.identity(spec.network.as_ref().unwrap()).unwrap(),
                vec![BrokerRoute::new(broker, 1, None, Arc::new(Echo)).unwrap()],
            )
            .await
            .unwrap();
        vms.push(row);
        children.push(child);
    }
    Fixture {
        runtime,
        vms,
        children,
        echo,
        listen,
        broker,
        _directory: directory,
    }
}
async fn connection(vm: usize, port: u16) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket
        .bind(format!("127.0.0.{}:0", 20 + vm).parse().unwrap())
        .unwrap();
    socket
        .connect(([127, 0, 0, 1], port).into())
        .await
        .unwrap_or_else(|error| panic!("VM {vm} listener {port}: {error}"))
}
async fn ping(stream: &mut TcpStream, byte: u8) {
    tokio::time::timeout(STEP_TIMEOUT, async {
        stream.write_u8(byte).await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), byte);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn refresh_is_scoped_and_recovery_preserves_live_egress_and_broker_streams() {
    let mut fixture = fixture().await;
    let mut brokers = [
        connection(0, fixture.broker).await,
        connection(1, fixture.broker).await,
    ];
    // Startup may find host broker routes before ordinary egress is registered.
    fixture.recover().await;
    let mut ordinary = [
        connection(0, fixture.listen).await,
        connection(1, fixture.listen).await,
    ];
    for stream in ordinary.iter_mut().chain(brokers.iter_mut()) {
        ping(stream, 1).await;
    }
    fixture.recover().await;
    for vm in &fixture.vms {
        let result = fixture
            .runtime
            .action(&vm.owner_id, &vm.id, VmAction::Refresh)
            .await
            .unwrap();
        assert_eq!(result.state, firemage_wire::VmState::Running);
        assert!(result.error.is_none(), "{:?}", result.error);
        assert!(fixture.runtime.is_egress_active(&vm.id).await);
    }
    for stream in ordinary.iter_mut().chain(brokers.iter_mut()) {
        ping(stream, 2).await;
    }
    // Refreshing one owner must not validate or tear down another owner's VM.
    let other = &fixture.vms[1];
    firemage_queries::set_process(
        &fixture.runtime.db,
        &other.id,
        other.pid.unwrap(),
        "stale-process".into(),
    )
    .await
    .unwrap();
    let first = &fixture.vms[0];
    fixture
        .runtime
        .action(&first.owner_id, &first.id, VmAction::Refresh)
        .await
        .unwrap();
    assert!(!fixture.runtime.egress_pending(&other.id).exists());
    assert!(fixture.children[1].try_wait().unwrap().is_none());
    for stream in ordinary.iter_mut().chain(brokers.iter_mut()) {
        ping(stream, 3).await;
    }
    fixture.runtime.egress().await.unwrap().shutdown().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

#[tokio::test]
async fn pending_repair_replaces_ordinary_routes_without_dropping_brokers_or_clearing_marker() {
    let mut fixture = fixture().await;
    fixture.recover().await;
    let mut ordinary = connection(0, fixture.listen).await;
    let mut broker = connection(0, fixture.broker).await;
    ping(&mut ordinary, 1).await;
    ping(&mut broker, 2).await;
    let vm = &fixture.vms[0];
    fixture.runtime.mark_egress_pending(&vm.id).unwrap();
    let spec: VmSpec = serde_json::from_str(&vm.spec).unwrap();
    let network: NetworkSpec = serde_json::from_str(
        &firemage_queries::network(
            &fixture.runtime.db,
            &vm.owner_id,
            &spec.network.as_ref().unwrap().network,
        )
        .await
        .unwrap()
        .spec,
    )
    .unwrap();
    fixture
        .runtime
        .restore_egress_registration(vm, &spec, &network)
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(STEP_TIMEOUT, ordinary.read(&mut [0u8; 1]))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    ping(&mut broker, 3).await;
    ping(&mut connection(0, fixture.listen).await, 4).await;
    assert!(
        fixture.runtime.egress_pending(&vm.id).exists(),
        "only successful network resume may clear quarantine"
    );
    fixture.runtime.egress().await.unwrap().shutdown().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

#[tokio::test]
async fn a_claimed_listener_port_is_quarantined_before_traffic_is_admitted() {
    let mut fixture = fixture().await;
    let blocker = TcpSocket::new_v4().unwrap();
    blocker.set_reuseaddr(true).unwrap();
    blocker
        .bind(([127, 0, 0, 1], fixture.listen).into())
        .unwrap();
    let blocker = blocker.listen(1).unwrap();
    fixture.runtime.recover_egress().await.unwrap();
    for vm in &fixture.vms {
        let current = firemage_queries::vm(&fixture.runtime.db, &vm.owner_id, &vm.id)
            .await
            .unwrap();
        assert!(
            current
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Address already in use")),
            "recovery did not report the occupied listener: {:?}",
            current.error
        );
        assert!(!fixture.runtime.is_egress_active(&vm.id).await);
        assert!(fixture.runtime.egress_pending(&vm.id).exists());
    }
    drop(blocker);
    let error = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, fixture.listen))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionRefused);
    fixture.runtime.egress().await.unwrap().shutdown().await;
    for child in &mut fixture.children {
        let _ = child.kill().await;
        child.wait().await.unwrap();
    }
}

#[tokio::test]
async fn unregistered_listener_port_remains_reserved_against_outbound_connections() {
    let mut fixture = fixture().await;
    let competing = TcpSocket::new_v4().unwrap();
    let error = competing
        .bind(([127, 0, 0, 1], fixture.listen).into())
        .expect_err("fixture released its listener port before recovery");
    assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
    fixture.recover().await;
    ping(&mut connection(0, fixture.listen).await, 9).await;
    fixture.runtime.egress().await.unwrap().shutdown().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

#[tokio::test]
async fn proxy_alias_rename_recomputes_name_grants_for_running_vms() {
    let mut fixture = fixture().await;
    fixture.recover().await;
    let vm = fixture.vms[0].clone();
    let proxy_input =
        |alias: &str| json!({"alias":alias, "proxy":{"url":"http://127.0.0.1:9", "dns":"proxy"}});
    let proxy = fixture
        .runtime
        .create_upstream_proxy(
            &vm.owner_id,
            serde_json::from_value(proxy_input("gateway")).unwrap(),
        )
        .await
        .unwrap();
    fixture.runtime.config.outbound_dns_delegations = Some(vec![
        serde_json::from_value(json!({"owner_username":"owner-0", "proxy_alias":"gateway",
            "hosts":["git.example.com"]}))
        .unwrap(),
    ]);
    let policy = fixture
        .runtime
        .create_egress_policy(
            &vm.owner_id,
            serde_json::from_value(json!({"alias":"forge", "policy":{"tunnels":[{
                "name":"forge", "listen_port":fixture.listen, "target_host":"git.example.com",
                "target_port":22, "connection":{"route":{"mode":"proxy","proxy":proxy.id},"dns":"proxy"}
            }]}}))
            .unwrap(),
        )
        .await
        .unwrap();
    // Attach in the stored spec; recovery registers it without host routing coordination.
    let mut spec: VmSpec = serde_json::from_str(&vm.spec).unwrap();
    spec.egress = None;
    spec.egress_policies = vec![policy.id].into();
    firemage_queries::update_vm_spec_live(
        &fixture.runtime.db,
        vm.clone(),
        vm.name.clone(),
        serde_json::to_string(&spec).unwrap(),
    )
    .await
    .unwrap();
    let egress = fixture.runtime.egress().await.unwrap().clone();
    egress.unregister(&vm.id).await;
    fixture.recover().await;
    let is_delegated = |policy: &EgressPolicy| match &policy.tunnels[0].upstream {
        Some(firemage_wire::UpstreamRoute::Inline { proxy }) => {
            proxy.delegated_dns_hosts.is_allowed("git.example.com")
        }
        route => panic!("unexpected tunnel route {route:?}"),
    };
    assert!(is_delegated(&egress.applied_policy(&vm.id).await.unwrap()));
    // The fixture has no host routing, so the live change isolates the VM and rolls the rename back.
    let outcome = fixture
        .runtime
        .update_upstream_proxy(
            &vm.owner_id,
            &proxy.id,
            serde_json::from_value(json!({"revision":proxy.revision, "alias":"renamed",
                "proxy":proxy_input("renamed")["proxy"]}))
            .unwrap(),
        )
        .await;
    assert!(
        outcome.is_err(),
        "an alias-only rename skipped the live update"
    );
    assert!(egress.applied_policy(&vm.id).await.is_none());
    assert!(fixture.runtime.egress_pending(&vm.id).exists());
    let stored = firemage_queries::upstream_proxy(&fixture.runtime.db, &vm.owner_id, &proxy.id)
        .await
        .unwrap();
    assert_eq!(stored.alias, "gateway");
    let renamed = firemage_orm::upstream_proxies::Model {
        alias: "renamed".into(),
        ..stored.clone()
    };
    for (row, granted) in [(&stored, true), (&renamed, false)] {
        let resolved = fixture
            .runtime
            .resolve_catalog_proxy(&vm.owner_id, row)
            .await
            .unwrap();
        assert_eq!(
            resolved.delegated_dns_hosts.is_allowed("git.example.com"),
            granted,
            "{}",
            row.alias
        );
    }
    egress.shutdown().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

#[tokio::test]
async fn one_vm_failing_recovery_neither_aborts_startup_nor_reopens_its_fence() {
    let mut fixture = fixture().await;
    // A pending repair of a VMM in a state Firemage does not know fails for that VM alone.
    let (failing, other) = (fixture.vms[0].clone(), fixture.vms[1].clone());
    let socket = std::path::Path::new(&failing.socket);
    fixture.children[0].kill().await.unwrap();
    fixture.children[0].wait().await.unwrap();
    let _ = std::fs::remove_file(socket);
    let config = socket.with_file_name(format!("{}-vmm.json", failing.name));
    fixture.children[0] = crate::vmm_fixture::spawn_with_state(socket, &config, "Halted").await;
    let pid = fixture.children[0].id().unwrap() as i32;
    firemage_queries::set_process(
        &fixture.runtime.db,
        &failing.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    fixture.runtime.mark_egress_pending(&failing.id).unwrap();
    fixture.runtime.recover_egress().await.unwrap();
    assert!(fixture.runtime.egress_pending(&failing.id).exists());
    assert!(!fixture.runtime.is_egress_active(&failing.id).await);
    assert!(fixture.runtime.is_egress_active(&other.id).await);
    fixture.runtime.egress().await.unwrap().shutdown().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

mod intent;
