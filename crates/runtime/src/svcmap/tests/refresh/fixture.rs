use crate::Runtime;
use firemage_wire::{ServiceMapCreate, VmSpec};
use serde_json::json;
use std::{net::TcpListener, sync::atomic::Ordering};

pub(super) struct Fixture {
    pub(super) runtime: Runtime,
    pub(super) row: firemage_orm::vms::Model,
    pub(super) map: firemage_orm::service_maps::Model,
    pub(super) occupied: TcpListener,
    pub(super) child: tokio::process::Child,
    pub(super) config: std::path::PathBuf,
    _directory: tempfile::TempDir,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "refresh-owner".into(), None, true, None)
            .await
            .unwrap()
            .id;
        let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupied.local_addr().unwrap().port();
        let mut runtime = Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                allow_trusted_vms: Some(true),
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
            &runtime.db,
            &owner,
            "refresh-network",
            json!({"name":"refresh-network","subnet":"10.247.93.0/24",
                "gateway":"10.247.93.1","policy":{"mode":"isolated"}})
            .to_string(),
        )
        .await
        .unwrap();
        let spec: VmSpec = serde_json::from_value(json!({
            "name":"refresh-vm","security":{"mode":"trusted"},"network":{
                "network":network.id,"address":"10.247.93.2","mac":"02:00:00:00:00:32"}
        }))
        .unwrap();
        let socket = directory.path().join("vmm.sock");
        let row = firemage_queries::insert_vm(
            &runtime.db,
            &owner,
            &spec.name,
            serde_json::to_string(&spec).unwrap(),
            socket.to_str().unwrap().into(),
        )
        .await
        .unwrap();
        let mut input: ServiceMapCreate = serde_json::from_value(json!({"definition":{
            "alias":"control","enabled":true,"listener":{"mode":"tcp","bind":{
                "address":"127.0.0.1","port":port}},
            "routes":[{"name":"control","guest_port":10080}]}
        }))
        .unwrap();
        input.definition.normalize().unwrap();
        input.bindings.push(firemage_wire::ServiceBinding {
            vm_id: row.id.clone(),
            route_id: input.definition.routes[0].id.clone(),
        });
        let map = firemage_queries::insert_service_map(&runtime.db, &owner, &input)
            .await
            .unwrap();
        let config = directory.path().join("vmm.json");
        std::fs::write(
            &config,
            serde_json::to_vec(&json!({"network-interfaces":[{
                "iface_id":"eth0","host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
                "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()
            }]}))
            .unwrap(),
        )
        .unwrap();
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
        let row = firemage_queries::set_vm_state(
            &runtime.db,
            row,
            "running",
            Some("unrelated diagnostic".into()),
            Some(pid),
        )
        .await
        .unwrap();
        runtime.services.enabled.store(true, Ordering::Release);
        runtime
            .services
            .blocked_vms
            .lock()
            .unwrap()
            .insert(row.id.clone());
        Self {
            runtime,
            row,
            map,
            occupied,
            child,
            config,
            _directory: directory,
        }
    }

    pub(super) async fn ensure_preserved(&mut self) {
        let current = firemage_queries::vm(&self.runtime.db, &self.row.owner_id, &self.row.id)
            .await
            .unwrap();
        assert_eq!(current.state, "running");
        assert_eq!(current.pid, self.row.pid);
        assert_eq!(current.process_start, self.row.process_start);
        assert!(self.child.try_wait().unwrap().is_none());
        self.ensure_listener_preserved();
    }

    pub(super) fn ensure_listener_preserved(&self) {
        assert_eq!(
            TcpListener::bind(self.occupied.local_addr().unwrap())
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AddrInUse
        );
    }

    pub(super) async fn close(&mut self) {
        self.runtime.shutdown_services().await;
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().await.unwrap();
        }
        self.child.wait().await.unwrap();
    }
}
