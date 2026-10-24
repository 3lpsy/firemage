use super::*;

#[tokio::test]
async fn snapshot_mount_identity_ignores_startup_but_rejects_content_binding_changes() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let definition = serde_json::from_value(json!({"name":"checkout", "source":{
        "kind":"remote", "endpoint_id":"workstation"
    }}))
    .unwrap();
    let mount = firemage_queries::insert_mount(&db, &owner.id, &definition, "remote:workstation")
        .await
        .unwrap();
    let mut spec: VmSpec = serde_json::from_value(json!({"name":"mounted", "mounts":[{
        "mount_id":mount.id, "guest_path":"/workspace", "startup":"blocking"
    }]}))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "mounted",
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let state = directory.path().join("state");
    let memory = directory.path().join("memory");
    std::fs::write(&state, "state").unwrap();
    std::fs::write(&memory, "memory").unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    runtime.restore_guest_boot_snapshot(&row.id, &json!({
        "version":2,"pid":null,"process_start":null,"vsock":true,"control":true,
        "status":{"generation":1,"mounts":[{"generation":1,"config":{
            "attachment":spec.mounts[0],"limits":firemage_mount_types::Limits::default(),"ignore":[]
        }}],"freezer":true,"terminal":false,"terminal_available":false,"missing":[]},
        "mount_run":{"run_token":uuid::Uuid::new_v4().to_string(),"phase":"suspended",
            "control_version":2,"boot_bindings":[],"freeze_owner":uuid::Uuid::new_v4().to_string()}
    })).unwrap();
    let mut saved = runtime.snapshot_record(&row, state, memory).await.unwrap();
    assert!(saved["mounts"][0].get("startup").is_none());
    // Records written before normalization retain a Blocking preference.
    saved["mounts"][0]["startup"] = json!("blocking");
    let path = runtime.snapshot_record_path(&row.id, &saved).unwrap();
    firemage_config::write_private(&path, &serde_json::to_vec(&saved).unwrap()).unwrap();
    spec.mounts[0].startup = firemage_mount_types::MountStartup::Background;
    let mut current = row.clone();
    current.spec = serde_json::to_string(&spec).unwrap();
    runtime
        .ensure_snapshot(&current, state, memory)
        .await
        .unwrap();
    for (field, value) in [
        ("guest_path", json!("/changed")),
        ("direction", json!("vm-to-host")),
    ] {
        let mut changed: Value = serde_json::from_str(&current.spec).unwrap();
        changed["mounts"][0][field] = value;
        current.spec = changed.to_string();
        assert!(
            runtime
                .ensure_snapshot(&current, state, memory)
                .await
                .is_err()
        );
        current.spec = serde_json::to_string(&spec).unwrap();
    }
    saved["mounts"][0]["startup"] = json!("invalid");
    firemage_config::write_private(&path, &serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(
        runtime
            .ensure_snapshot(&current, state, memory)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn managed_snapshot_rejects_tampering_foreign_vm_and_changed_network() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let network = json!({"name":"restricted", "subnet":"172.30.0.0/24", "gateway":"172.30.0.1", "subnet6":"fd77:30::/64", "gateway6":"fd77:30::1", "policy":{"mode":"firemage-only"}});
    firemage_queries::insert_network(&db, &user.id, "restricted", network.to_string())
        .await
        .unwrap();
    let spec = json!({"name":"test", "network":{"network":"restricted", "address":"172.30.0.2", "address6":"fd77:30::2", "mac":"02:00:00:00:00:02"}});
    let row = firemage_queries::insert_vm(
        &db,
        &user.id,
        "test",
        spec.to_string(),
        "/tmp/test.sock".into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let state = dir.path().join("state");
    let memory = dir.path().join("memory");
    tokio::fs::write(&state, b"snapshot-device-state")
        .await
        .unwrap();
    tokio::fs::write(&memory, b"guest-memory").await.unwrap();
    let state = state.to_str().unwrap();
    let memory = memory.to_str().unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
    save_network_record(&runtime, &row, state, memory).await;
    assert_eq!(
        runtime
            .ensure_snapshot(&row, state, memory)
            .await
            .unwrap()
            .as_deref(),
        Some("02:ab:00:00:00:01")
    );
    let mut other = row.clone();
    other.id = uuid::Uuid::new_v4().to_string();
    assert!(
        runtime
            .ensure_snapshot(&other, state, memory)
            .await
            .is_err()
    );
    for (field, value) in [
        ("address", json!("172.30.0.3")),
        ("address6", json!("fd77:30::3")),
        ("address6", json!(null)),
    ] {
        let mut changed = spec.clone();
        changed["network"][field] = value;
        other = row.clone();
        other.spec = changed.to_string();
        assert!(
            runtime
                .ensure_snapshot(&other, state, memory)
                .await
                .is_err()
        );
    }
    tokio::fs::write(state, b"different-device-state")
        .await
        .unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
}

#[tokio::test]
async fn snapshot_network_renames_preserve_uuid_provenance_and_legacy_names_cannot_rebind() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let original = json!({"name":"original","subnet":"10.90.1.0/24","gateway":"10.90.1.1","policy":{"mode":"isolated"}});
    let network =
        firemage_queries::insert_network(&db, &owner.id, "original", original.to_string())
            .await
            .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let spec: VmSpec = serde_json::from_value(json!({"name":"snapshot-rename","network":{
        "network":network.id,"address":"10.90.1.10","mac":"02:00:00:00:00:10"
    }}))
    .unwrap();
    let vm = runtime.define(&owner.id, spec).await.unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    let state = dir.path().join("rename-state");
    let memory = dir.path().join("rename-memory");
    std::fs::write(&state, b"snapshot-state").unwrap();
    std::fs::write(&memory, b"snapshot-memory").unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    save_network_record(&runtime, &row, state, memory).await;
    let current = runtime.snapshot_record(&row, state, memory).await.unwrap();
    let record_path = runtime.snapshot_record_path(&row.id, &current).unwrap();
    let mut legacy = current.clone();
    legacy.as_object_mut().unwrap().remove("version");
    legacy["network"]["attachment"]["network"] = json!("original");
    firemage_config::write_private(&record_path, &serde_json::to_vec(&legacy).unwrap()).unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    let mut other_spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let mut other_definition = original.clone();
    other_definition["name"] = json!("other-network");
    let other = firemage_queries::insert_network(
        &runtime.db,
        &owner.id,
        "other-network",
        other_definition.to_string(),
    )
    .await
    .unwrap();
    other_spec.network.as_mut().unwrap().network = other.id;
    let mut rebound = row.clone();
    rebound.spec = serde_json::to_string(&other_spec).unwrap();
    assert!(
        runtime
            .ensure_snapshot(&rebound, state, memory)
            .await
            .is_err()
    );
    let mut renamed = original;
    renamed["name"] = json!("renamed");
    firemage_queries::update_network(&runtime.db, network, renamed.to_string())
        .await
        .unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
    firemage_config::write_private(&record_path, &serde_json::to_vec(&current).unwrap()).unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    assert!(
        runtime
            .ensure_snapshot(&rebound, state, memory)
            .await
            .is_err()
    );
    let mut changed_policy = renamed;
    changed_policy["policy"] = json!({"mode":"unrestricted"});
    let network = firemage_queries::network(&runtime.db, &owner.id, "renamed")
        .await
        .unwrap();
    firemage_queries::update_network(&runtime.db, network, changed_policy.to_string())
        .await
        .unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
}

#[tokio::test]
async fn legacy_snapshot_without_a_network_remains_compatible_and_malformed_record_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let mut expected = json!({"version":2,"network":{"attachment":null,"definition":null}});
    let mut legacy = json!({"network":{"attachment":null,"definition":null}});
    runtime
        .normalize_snapshot_network("unused", &mut legacy, &mut expected)
        .await
        .unwrap();
    assert_eq!(legacy, expected);
    for mut malformed in [
        json!("invalid"),
        json!({"network":{"attachment":"invalid"}}),
    ] {
        let mut expected = json!({"version":2,"network":{"attachment":null,"definition":null}});
        let result = runtime
            .normalize_snapshot_network("unused", &mut malformed, &mut expected)
            .await;
        assert!(result.is_err() || malformed != expected);
    }
}

// B2: records written before `web_terminal` had session limits hold only the command.
#[tokio::test]
async fn snapshot_records_from_before_session_limits_still_restore() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let network = json!({"name":"restricted", "subnet":"172.30.0.0/24", "gateway":"172.30.0.1", "policy":{"mode":"firemage-only"}});
    firemage_queries::insert_network(&db, &user.id, "restricted", network.to_string())
        .await
        .unwrap();
    let spec = json!({"name":"test", "web_terminal":{"command":["/bin/bash"]}, "network":{"network":"restricted", "address":"172.30.0.2", "mac":"02:00:00:00:00:02"}});
    let row = firemage_queries::insert_vm(
        &db,
        &user.id,
        "test",
        spec.to_string(),
        "/tmp/t.sock".into(),
    )
    .await
    .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(dir.path().into()),
        ..Default::default()
    };
    let runtime = Runtime::new(db, config);
    let (state, memory) = (dir.path().join("state"), dir.path().join("memory"));
    tokio::fs::write(&state, b"state").await.unwrap();
    tokio::fs::write(&memory, b"memory").await.unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    let mut record = runtime.snapshot_record(&row, state, memory).await.unwrap();
    record["web_terminal"] = json!({"command":["/bin/bash"]});
    let path = runtime.snapshot_record_path(&row.id, &record).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    firemage_config::write_private(&path, &serde_json::to_vec(&record).unwrap()).unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    // Commands, users and sessions resolve per connection, so editing them keeps restores.
    let mut edited = row.clone();
    let mut terminal = spec.clone();
    terminal["web_terminal"] =
        json!({"command":["/bin/sh"], "user":"agent", "sessions":{"claude":{}}});
    edited.spec = terminal.to_string();
    runtime
        .ensure_snapshot(&edited, state, memory)
        .await
        .unwrap();
    let mut changed = row.clone();
    let mut spec = spec;
    spec["web_terminal"]["max_sessions"] = json!(4);
    changed.spec = spec.to_string();
    let error = runtime
        .ensure_snapshot(&changed, state, memory)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("web_terminal"), "{error}");
    // Turning on a PTY for the main process after the snapshot is refused the same way.
    let mut tty = row.clone();
    let mut spec: serde_json::Value = serde_json::from_str(&row.spec).unwrap();
    spec["workload"] = json!({"tty": true});
    tty.spec = spec.to_string();
    let error = runtime
        .ensure_snapshot(&tty, state, memory)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("workload.tty"), "{error}");
}

#[test]
fn load_errors_name_a_firecracker_format_mismatch() {
    let fault = anyhow::anyhow!(
        r#"Firecracker HTTP 400: {{"fault_message":"Load snapshot error: Invalid data version: 10.0.0"}}"#
    );
    let error = describe_load_error(fault).to_string();
    assert!(
        error.starts_with("snapshot was saved by an incompatible Firecracker release")
            && error.contains("10.0.0"),
        "{error}"
    );
    let other = describe_load_error(anyhow::anyhow!("Firecracker HTTP 400: bad path")).to_string();
    assert_eq!(other, "Firecracker HTTP 400: bad path");
}

async fn save_network_record(
    runtime: &Runtime,
    row: &firemage_orm::vms::Model,
    state: &str,
    memory: &str,
) {
    let mut record = runtime.snapshot_record(row, state, memory).await.unwrap();
    record["gateway_mac"] = json!("02:AB:00:00:00:01");
    let path = runtime.snapshot_record_path(&row.id, &record).unwrap();
    firemage_config::write_private(&path, &serde_json::to_vec(&record).unwrap()).unwrap();
}

#[test]
fn saved_gateway_identity_is_required_for_ipv6_and_validated_before_restore() {
    let mut spec: VmSpec = serde_json::from_value(json!({"name":"saved-network", "network":{
        "network":"net", "address":"192.0.2.2", "address6":"fd30::2", "mac":"02:00:00:00:00:02"
    }}))
    .unwrap();
    for value in [
        json!(null),
        json!(7),
        json!("00:00:00:00:00:00"),
        json!("ff:ff:ff:ff:ff:ff"),
        json!("02:00:00:00:00:01 dev eth0"),
    ] {
        assert!(
            crate::snapshot_restore::saved_gateway_mac(&mut json!({"gateway_mac": value}), &spec)
                .is_err()
        );
    }
    assert!(crate::snapshot_restore::saved_gateway_mac(&mut json!({}), &spec).is_err());
    assert_eq!(
        crate::snapshot_restore::saved_gateway_mac(
            &mut json!({"gateway_mac":"02:AB:00:00:00:01"}),
            &spec
        )
        .unwrap()
        .as_deref(),
        Some("02:ab:00:00:00:01")
    );
    spec.network.as_mut().unwrap().address6 = None;
    assert!(
        crate::snapshot_restore::saved_gateway_mac(&mut json!({}), &spec)
            .unwrap()
            .is_none()
    );
    spec.network = None;
    assert!(
        crate::snapshot_restore::saved_gateway_mac(
            &mut json!({"gateway_mac":"02:ab:00:00:00:01"}),
            &spec
        )
        .is_err()
    );
}

#[tokio::test]
async fn trusted_snapshot_reclaim_mode_cannot_change_in_either_direction() {
    let root = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let mut spec: VmSpec =
        serde_json::from_value(json!({"name":"vm", "security":{"mode":"trusted"},
        "memory_management":{"reclaim":true}}))
        .unwrap();
    let mut row = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "vm",
        serde_json::to_string(&spec).unwrap(),
        "/unused.sock".into(),
    )
    .await
    .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(root.path().into()),
            ..Default::default()
        },
    );
    let state = root.path().join("state");
    let memory = root.path().join("memory");
    std::fs::write(&state, b"state").unwrap();
    std::fs::write(&memory, b"memory").unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    spec.memory_management.reclaim = false;
    row.spec = serde_json::to_string(&spec).unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
    let saved = runtime.snapshot_record(&row, state, memory).await.unwrap();
    let path = runtime.snapshot_record_path(&row.id, &saved).unwrap();
    firemage_config::write_private(&path, &serde_json::to_vec(&saved).unwrap()).unwrap();
    spec.memory_management.reclaim = true;
    row.spec = serde_json::to_string(&spec).unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
}
