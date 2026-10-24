use crate::Runtime;
use firemage_wire::{ServiceMapCreate, ServiceMapUpdate, VmAction, VmSpec};
use serde_json::json;
use std::{net::TcpListener, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

// The disposable VMM waits at InstanceStart so the test can cause a late listener failure.
const API: &str = r#"
import json, signal, socket, sys
signal.alarm(120)
listener = socket.socket(socket.AF_UNIX)
listener.bind(sys.argv[-1])
listener.listen()
started = False
print('ready', flush=True)
while True:
    stream, _ = listener.accept()
    with stream:
        data = stream.recv(65536)
        if not data:
            continue
        path = data.split(b' ', 2)[1]
        if path == b'/actions':
            print('starting', flush=True)
            assert sys.stdin.readline().strip() == 'continue'
            started = True
        value = json.load(open(sys.argv[1])) if path == b'/vm/config' else {'state': 'Running' if started else 'Not started'}
        body = json.dumps(value).encode()
        stream.sendall(b'HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: ' + str(len(body)).encode() + b'\r\n\r\n' + body)
"#;

struct Fixture {
    _directory: tempfile::TempDir,
    _occupied: TcpListener,
    runtime: Runtime,
    row: firemage_orm::vms::Model,
    input: ServiceMapCreate,
    map: firemage_orm::service_maps::Model,
    child: tokio::process::Child,
    output: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
            .await
            .unwrap();
        let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupied.local_addr().unwrap().port();
        let mut runtime = Runtime::new(
            db.clone(),
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_trusted_vms: Some(true),
                // Cleanup must fail locally before any host routing command can run.
                network_route_table: Some(0),
                service_map_policy: Some(
                    serde_json::from_value(json!({
                        "enabled":true,"worker_uid":65534,"worker_gid":65534,
                        "grants":[{"addresses":["127.0.0.1/32"],
                            "ports":[{"first":port,"last":port}],"modes":["tcp"]}]
                    }))
                    .unwrap(),
                ),
                ..Default::default()
            },
        );
        runtime.routing_admission_fixture = true;
        let network = firemage_queries::insert_network(
            &db,
            &owner.id,
            "late-start",
            json!({"name":"late-start","subnet":"10.247.93.0/24",
            "gateway":"10.247.93.1","policy":{"mode":"isolated"}})
            .to_string(),
        )
        .await
        .unwrap();
        let spec: VmSpec = serde_json::from_value(json!({
            "name":"late-start","security":{"mode":"trusted"},"network":{
                "network":network.id,"address":"10.247.93.2","mac":"02:00:00:00:00:32"}
        }))
        .unwrap();
        let socket = directory.path().join("vmm.sock");
        let row = firemage_queries::insert_vm(
            &db,
            &owner.id,
            &spec.name,
            serde_json::to_string(&spec).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let mut input: ServiceMapCreate = serde_json::from_value(json!({"definition":{
            "alias":"control","enabled":false,"listener":{"mode":"tcp","bind":{
                "address":"127.0.0.1","port":port}},
            "routes":[{"name":"control","guest_port":10080}]}
        }))
        .unwrap();
        input.definition.normalize().unwrap();
        input.bindings.push(firemage_wire::ServiceBinding {
            vm_id: row.id.clone(),
            route_id: input.definition.routes[0].id.clone(),
        });
        let map = firemage_queries::insert_service_map(&db, &owner.id, &input)
            .await
            .unwrap();
        let config = directory.path().join("vmm.json");
        std::fs::write(
        &config,
        serde_json::to_vec(&json!({
            "boot-source":{"kernel_image_path":"/fixture-kernel"},
            "drives":[{"is_root_device":true}],
            "network-interfaces":[{
                "iface_id":"eth0","host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
                "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()
            }]
        }))
        .unwrap(),
    )
    .unwrap();
        let mut child = tokio::process::Command::new("python3")
            .args(["-u", "-c", API])
            .arg(config)
            .arg("--api-sock")
            .arg(socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        assert_eq!(output.next_line().await.unwrap().as_deref(), Some("ready"));
        let pid = child.id().unwrap() as i32;
        let identity = crate::process::identity(pid).unwrap();
        firemage_queries::set_process(&db, &row.id, pid, identity.clone())
            .await
            .unwrap();
        let row = firemage_queries::vm(&db, &owner.id, &row.id).await.unwrap();
        // A diagnostic bypasses receipt caching; admission still checks the fake NIC and process.
        let row = firemage_queries::set_vm_state(
            &db,
            row,
            "ready",
            Some("fixture admission requires inspection".into()),
            Some(pid),
        )
        .await
        .unwrap();
        Self {
            _directory: directory,
            _occupied: occupied,
            runtime,
            row,
            input,
            map,
            child,
            output,
        }
    }

    async fn starting(&mut self) -> tokio::task::JoinHandle<anyhow::Result<firemage_wire::Vm>> {
        let (action_runtime, action_row) = (self.runtime.clone(), self.row.clone());
        // Cancel the operation itself to model daemon loss, not a disconnected HTTP request.
        let action = tokio::spawn(async move {
            action_runtime
                .action_inner(&action_row.owner_id, &action_row.id, VmAction::start())
                .await
        });
        let gate = tokio::time::timeout(Duration::from_secs(5), self.output.next_line())
            .await
            .unwrap()
            .unwrap();
        if gate.is_none() {
            panic!(
                "Start completed before the boot gate: {:?}",
                action.await.unwrap()
            );
        }
        assert_eq!(gate.as_deref(), Some("starting"));
        assert_eq!(
            firemage_queries::vm(&self.runtime.db, &self.row.owner_id, &self.row.id)
                .await
                .unwrap()
                .state,
            "starting"
        );
        action
    }

    async fn release(&mut self) {
        self.child
            .stdin
            .take()
            .unwrap()
            .write_all(b"continue\n")
            .await
            .unwrap();
    }

    fn restarted(&self) -> Runtime {
        let mut runtime = Runtime::new(self.runtime.db.clone(), self.runtime.config.clone());
        runtime.routing_admission_fixture = true;
        runtime
    }
}

#[tokio::test]
async fn late_service_failure_rolls_back_a_successfully_booted_start() {
    let mut fixture = Fixture::new().await;
    let action = fixture.starting().await;
    // Persist a revision after preflight; bind must fail before any service worker is spawned.
    fixture.input.definition.enabled = true;
    firemage_queries::update_service_map(
        &fixture.runtime.db,
        &fixture.row.owner_id,
        &fixture.map.id,
        &ServiceMapUpdate {
            revision: fixture.map.revision as u64,
            definition: fixture.input.definition.clone(),
            bindings: None,
        },
    )
    .await
    .unwrap();
    fixture.release().await;
    let error = tokio::time::timeout(Duration::from_secs(10), action)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(
        error.chain().any(|cause| cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::AddrInUse)),
        "{error:#}"
    );
    let failed = firemage_queries::vm(&fixture.runtime.db, &fixture.row.owner_id, &fixture.row.id)
        .await
        .unwrap();
    assert_eq!(failed.state, "failed");
    assert!(failed.pid.is_none());
    assert!(failed.error.is_some());
    assert!(!crate::process::is_alive(
        fixture.row.pid.unwrap(),
        fixture.row.process_start.as_deref().unwrap()
    ));
    fixture.child.wait().await.unwrap();
    fixture.runtime.shutdown_services().await;
}

#[tokio::test]
async fn interrupted_late_service_hook_is_failed_on_reopen() {
    let mut fixture = Fixture::new().await;
    let action = fixture.starting().await;
    let hook = fixture
        .runtime
        .lock(&format!("service-map:{}", fixture.map.id))
        .await;
    fixture.release().await;
    let mut row = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let row =
                firemage_queries::vm(&fixture.runtime.db, &fixture.row.owner_id, &fixture.row.id)
                    .await
                    .unwrap();
            if row.state == "running" {
                break row;
            }
            assert!(!action.is_finished(), "Start ended before the service hook");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!action.is_finished());
    action.abort();
    assert!(action.await.unwrap_err().is_cancelled());
    drop(hook);
    assert!(crate::process::is_alive(
        row.pid.unwrap(),
        row.process_start.as_deref().unwrap()
    ));
    row.error = Some("fixture admission requires inspection".into());
    let restarted = fixture.restarted();
    let recovered = restarted.refresh(row.clone()).await.unwrap();
    assert_eq!(
        recovered.state, "failed",
        "unfinished service admission was adopted"
    );
    assert!(recovered.pid.is_none());
    assert!(!crate::process::is_alive(
        row.pid.unwrap(),
        row.process_start.as_deref().unwrap()
    ));
    fixture.child.wait().await.unwrap();
    restarted.shutdown_services().await;
}

#[tokio::test]
async fn completed_start_survives_reopen() {
    let mut fixture = Fixture::new().await;
    let action = fixture.starting().await;
    fixture.release().await;
    let vm = tokio::time::timeout(Duration::from_secs(5), action)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(vm.state, firemage_wire::VmState::Running);
    let mut row = firemage_queries::vm(&fixture.runtime.db, &fixture.row.owner_id, &fixture.row.id)
        .await
        .unwrap();
    row.error = Some("fixture admission requires inspection".into());
    let restarted = fixture.restarted();
    let observed = restarted.refresh(row.clone()).await.unwrap();
    assert_eq!(observed.state, "running");
    assert!(crate::process::is_alive(
        row.pid.unwrap(),
        row.process_start.as_deref().unwrap()
    ));
    fixture.child.kill().await.unwrap();
    fixture.child.wait().await.unwrap();
    restarted.shutdown_services().await;
}
