use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;

#[tokio::test]
async fn observation_receipt_invalidates_changed_authority_and_never_skips_fresh_admission() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "receipt-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let network = firemage_queries::insert_network(
        &db,
        &owner,
        "receipt-network",
        json!({"name":"receipt-network","subnet":"127.0.0.0/8","gateway":"127.0.0.1"}).to_string(),
    )
    .await
    .unwrap();
    let spec: VmSpec =
        serde_json::from_value(json!({"name":"receipt-vm","security":{"mode":"trusted"},
        "network":{"network":network.id,"address":"127.0.0.23","mac":"02:00:00:00:00:23"}}))
        .unwrap();
    let socket = directory.path().join("receipt.sock");
    let mut row = firemage_queries::insert_vm(
        &db,
        &owner,
        "receipt-vm",
        serde_json::to_string(&spec).unwrap(),
        socket.to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let config = directory.path().join("vmm.json");
    std::fs::write(
        &config,
        serde_json::to_vec(&json!({"network-interfaces":[{
        "iface_id":"eth0","host_dev_name":firemage_network::identifiers(&row.id).unwrap().0,
        "guest_mac":spec.network.as_ref().unwrap().mac().unwrap()}]}))
        .unwrap(),
    )
    .unwrap();
    let mut child = crate::vmm_fixture::spawn(&socket, &config).await;
    row.pid = Some(child.id().unwrap() as i32);
    row.process_start = Some(firemage_runtime_process::identity(row.pid.unwrap()).unwrap());
    row.state = "running".into();
    let mut runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    runtime.routing_admission_fixture = true;
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    assert!(runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .network_receipts
        .lock()
        .await
        .get_mut(&row.id)
        .unwrap()
        .expires = std::time::Instant::now();
    assert!(
        !runtime.is_network_receipt_current(&row).await.unwrap(),
        "unchanged observations must expire and audit later host policy"
    );
    for changed in [
        firemage_orm::vms::Model {
            error: Some("previous failure".into()),
            ..row.clone()
        },
        firemage_orm::vms::Model {
            state: "paused".into(),
            ..row.clone()
        },
        firemage_orm::vms::Model {
            process_start: Some("different-start".into()),
            ..row.clone()
        },
        firemage_orm::vms::Model {
            spec: serde_json::to_string(&VmSpec {
                socks_listener: None,
                name: "changed".into(),
                ..spec.clone()
            })
            .unwrap(),
            ..row.clone()
        },
    ] {
        runtime
            .ensure_recovered_network_identity(&row)
            .await
            .unwrap();
        assert!(!runtime.is_network_receipt_current(&changed).await.unwrap());
    }
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    runtime.mark_egress_pending(&row.id).unwrap();
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    assert!(!runtime.network_receipts.lock().await.contains_key(&row.id));
    assert!(runtime.egress_pending(&row.id).exists());
    let valid_nic = std::fs::read(&config).unwrap();
    std::fs::write(&config, b"{\"network-interfaces\":[]}").unwrap();
    assert!(
        runtime
            .ensure_recovered_network_identity(&row)
            .await
            .is_err()
    );
    assert!(!runtime.network_receipts.lock().await.contains_key(&row.id));
    assert!(runtime.egress_pending(&row.id).exists());
    std::fs::write(&config, valid_nic).unwrap();
    std::fs::remove_file(runtime.egress_pending(&row.id)).unwrap();
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    let mut changed_network: serde_json::Value = serde_json::from_str(&network.spec).unwrap();
    changed_network["gateway"] = json!("127.0.0.2");
    firemage_queries::update_network(&runtime.db, network, changed_network.to_string())
        .await
        .unwrap();
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    runtime.config.network_rule_priority = Some(90);
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    runtime.services_vm_stopped(&row.id).await;
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    let moved_socket = socket.with_extension("previous");
    std::fs::rename(&socket, &moved_socket).unwrap();
    let replacement = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    drop(replacement);
    std::fs::remove_file(&socket).unwrap();
    std::fs::rename(moved_socket, &socket).unwrap();
    runtime
        .ensure_recovered_network_identity(&row)
        .await
        .unwrap();
    std::fs::write(&config, b"{\"network-interfaces\":[]}").unwrap();
    assert!(
        runtime
            .ensure_recovered_network_identity(&row)
            .await
            .is_err()
    );
    assert!(!runtime.is_network_receipt_current(&row).await.unwrap());
    child.kill().await.unwrap();
    child.wait().await.unwrap();
}
