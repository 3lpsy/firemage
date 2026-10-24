use crate::Runtime;
use firemage_wire::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serde_json::json;
use std::sync::atomic::Ordering;

mod guest_agent_tests;

async fn fixture() -> (tempfile::TempDir, Runtime, String, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    (directory, runtime, admin, owner, other)
}
async fn vm(runtime: &Runtime, owner: &str, name: &str) -> firemage_orm::vms::Model {
    firemage_queries::insert_vm(
        &runtime.db,
        owner,
        name,
        json!({"name":name}).to_string(),
        format!("/tmp/{name}.sock"),
    )
    .await
    .unwrap()
}
async fn grant(runtime: &Runtime, owner: &str, vm: &str) -> HardwareGrant {
    let device = firemage_queries::insert_hardware_device(
        &runtime.db,
        "phone",
        &HardwareIdentity::Usbmuxd {
            udid: "00008030-0011223344556677".into(),
        },
        HardwareLifetime::Durable,
        uuid::Uuid::new_v4(),
    )
    .await
    .unwrap();
    let grant = HardwareGrant {
        id: uuid::Uuid::new_v4(),
        device: device.id.parse().unwrap(),
        access: HardwareAccess::Usbmuxd,
    };
    firemage_queries::update_vm_hardware(
        &runtime.db,
        owner,
        vm,
        &HardwareUpdate {
            revision: 0,
            desired: HardwareGrants {
                grants: vec![grant.clone()],
                recording: false,
            },
        },
        &HardwareEndpoints {
            usbmuxd: Some(23001),
            bluetooth: None,
        },
        true,
    )
    .await
    .unwrap();
    grant
}

#[tokio::test]
async fn actors_are_instance_bound_and_recheck_disabled_and_admin_state() {
    let (_dir, runtime, admin, owner, _) = fixture().await;
    let actor = runtime.hardware_actor(&admin).await.unwrap();
    let another = Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert!(another.hardware_inventory(&actor).await.is_err());
    let mut user = firemage_queries::user(&runtime.db, &admin)
        .await
        .unwrap()
        .into_active_model();
    user.admin = Set(false);
    user.update(&runtime.db).await.unwrap();
    assert!(runtime.ensure_hardware_administrator(&actor).await.is_err());
    let actor = runtime.hardware_actor(&owner).await.unwrap();
    let mut user = firemage_queries::user(&runtime.db, &owner)
        .await
        .unwrap()
        .into_active_model();
    user.disabled = Set(true);
    user.update(&runtime.db).await.unwrap();
    assert!(runtime.hardware_inventory(&actor).await.is_err());
    assert!(runtime.hardware_actor(&owner).await.is_err());
}

#[tokio::test]
async fn local_authority_requires_the_engine_lock_and_keeps_direct_owner_disabled() {
    let (directory, runtime, _, _, _) = fixture().await;
    let owner = firemage_queries::ensure_direct_owner(&runtime.db)
        .await
        .unwrap()
        .id;
    assert!(runtime.hardware_actor(&owner).await.is_err());
    let path = directory.path().join("server.lock");
    let lock = std::fs::File::create(&path).unwrap();
    lock.try_lock().unwrap();
    let actor = runtime
        .hardware_actor_for_locked_engine(&owner, &lock)
        .await
        .unwrap();
    drop(lock);
    assert!(std::fs::File::open(&path).unwrap().try_lock().is_err());
    assert!(runtime.is_hardware_administrator(&actor).await.unwrap());
    let wrong = tempfile::tempfile().unwrap();
    assert!(
        runtime
            .hardware_actor_for_locked_engine(&owner, &wrong)
            .await
            .is_err()
    );
    let row = firemage_queries::user(&runtime.db, &owner).await.unwrap();
    assert!(row.disabled && !row.admin && row.password_hash.is_none());
    drop(actor);
    std::fs::File::open(&path).unwrap().try_lock().unwrap();
}

#[tokio::test]
async fn owner_can_withdraw_offline_but_cannot_expand_and_reservation_survives() {
    let (_dir, runtime, admin, owner, other) = fixture().await;
    let vm = vm(&runtime, &owner, "owner-vm").await;
    let attached = grant(&runtime, &owner, &vm.id).await;
    let actor = runtime.hardware_actor(&owner).await.unwrap();
    let stranger = runtime.hardware_actor(&other).await.unwrap();
    assert!(runtime.vm_hardware(&stranger, &vm.id).await.is_err());
    assert!(
        runtime
            .hardware_device(&stranger, &attached.device.to_string())
            .await
            .is_err()
    );
    let mut changed = attached.clone();
    changed.id = uuid::Uuid::new_v4();
    assert!(
        runtime
            .update_hardware(
                &actor,
                &vm.id,
                HardwareUpdate {
                    revision: 1,
                    desired: HardwareGrants {
                        grants: vec![changed],
                        recording: false
                    }
                }
            )
            .await
            .is_err()
    );
    let status = runtime
        .update_hardware(
            &actor,
            &vm.id,
            HardwareUpdate {
                revision: 1,
                desired: HardwareGrants::default(),
            },
        )
        .await
        .unwrap();
    assert_eq!(status.revision, 2);
    assert_eq!(status.endpoints.usbmuxd, Some(23001));
    assert!(status.desired.grants.is_empty() && !status.pending);
    assert!(runtime.hardware.backends.get().is_none());
    assert!(
        runtime
            .update_hardware(
                &actor,
                &vm.id,
                HardwareUpdate {
                    revision: 1,
                    desired: HardwareGrants::default()
                }
            )
            .await
            .is_err()
    );
    let policy: EgressPolicy =
        serde_json::from_value(json!({"http":{"port":23001,"rules":[]}})).unwrap();
    assert!(
        runtime
            .ensure_hardware_ports(&vm.id, Some(&policy))
            .await
            .is_err()
    );
    let admin = runtime.hardware_actor(&admin).await.unwrap();
    assert!(
        runtime
            .update_hardware(
                &admin,
                &vm.id,
                HardwareUpdate {
                    revision: 2,
                    desired: HardwareGrants {
                        grants: vec![attached],
                        recording: false
                    }
                }
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn recovery_keeps_a_removed_devices_port_reservation_without_requiring_a_nic() {
    let (_dir, runtime, _, owner, _) = fixture().await;
    let vm = vm(&runtime, &owner, "withdrawn-vm").await;
    grant(&runtime, &owner, &vm.id).await;
    let actor = runtime.hardware_actor(&owner).await.unwrap();
    runtime
        .update_hardware(
            &actor,
            &vm.id,
            HardwareUpdate {
                revision: 1,
                desired: HardwareGrants::default(),
            },
        )
        .await
        .unwrap();
    let mut row = vm.clone().into_active_model();
    row.state = Set("running".into());
    row.update(&runtime.db).await.unwrap();
    runtime.recover_hardware().await.unwrap();
    let state = runtime.vm_hardware(&actor, &vm.id).await.unwrap();
    assert_eq!(state.endpoints.usbmuxd, Some(23001));
    assert!(!state.pending);
    assert!(state.error.is_none());
    assert!(!runtime.egress_pending(&vm.id).exists());
    assert!(runtime.hardware.backends.get().is_none());
}

#[tokio::test]
async fn disabled_inventory_starts_no_backend_task_or_listener() {
    let (_dir, runtime, admin, _, _) = fixture().await;
    let actor = runtime.hardware_actor(&admin).await.unwrap();
    runtime.activate_hardware().await.unwrap();
    assert!(runtime.hardware.backends.get().is_none());
    let inventory = runtime.hardware_inventory(&actor).await.unwrap();
    assert!(inventory.observations.is_empty());
    assert!(
        inventory
            .capabilities
            .iter()
            .all(|capability| capability.state == HardwareState::Disabled)
    );
    assert!(runtime.hardware.task.lock().await.is_none());
    assert!(runtime.hardware.sessions.lock().await.is_empty());
    assert!(runtime.egress.get().is_none());
    assert!(
        runtime
            .stop_hardware_discovery(&actor, &uuid::Uuid::new_v4().to_string())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn owner_change_clears_authority_and_counts_but_retains_endpoint_and_id_high_water() {
    let (_dir, runtime, _, owner, other) = fixture().await;
    let row = vm(&runtime, &owner, "transfer").await;
    grant(&runtime, &owner, &row.id).await;
    firemage_queries::allocate_usbmuxd_ids(&runtime.db, &owner, &row.id, 3)
        .await
        .unwrap();
    let counts = runtime
        .hardware
        .counts
        .lock()
        .await
        .entry(row.id.clone())
        .or_default()
        .clone();
    counts.up.store(123, Ordering::Relaxed);
    let mut changed = row.into_active_model();
    changed.owner_id = Set(other.clone());
    let changed = changed.update(&runtime.db).await.unwrap();
    runtime.reconcile_hardware_vm(&changed).await;
    let row = firemage_queries::hardware_row(&runtime.db, &changed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.owner_id, other);
    assert_eq!(row.usbmuxd_id_high_water, 3);
    assert!(
        serde_json::from_str::<HardwareGrants>(&row.desired)
            .unwrap()
            .grants
            .is_empty()
    );
    assert_eq!(
        serde_json::from_str::<HardwareEndpoints>(&row.endpoints)
            .unwrap()
            .usbmuxd,
        Some(23001)
    );
    assert!(
        !runtime
            .hardware
            .counts
            .lock()
            .await
            .contains_key(&changed.id)
    );
}

#[tokio::test]
async fn vm_device_counters_exclude_other_vms() {
    let (_dir, runtime, _, owner, _) = fixture().await;
    let first = vm(&runtime, &owner, "first").await;
    let second = vm(&runtime, &owner, "second").await;
    let grant = grant(&runtime, &owner, &first.id).await;
    firemage_queries::update_vm_hardware(
        &runtime.db,
        &owner,
        &second.id,
        &HardwareUpdate {
            revision: 0,
            desired: HardwareGrants {
                grants: vec![HardwareGrant {
                    id: uuid::Uuid::new_v4(),
                    ..grant.clone()
                }],
                recording: false,
            },
        },
        &HardwareEndpoints {
            usbmuxd: Some(23002),
            bluetooth: None,
        },
        true,
    )
    .await
    .unwrap();
    {
        let mut counts = runtime.hardware.device_counts.lock().unwrap();
        counts
            .entry((first.id.clone(), grant.device))
            .or_default()
            .up
            .store(12, Ordering::Relaxed);
        counts
            .entry((second.id.clone(), grant.device))
            .or_default()
            .up
            .store(34, Ordering::Relaxed);
    }
    let actor = runtime.hardware_actor(&owner).await.unwrap();
    let first = runtime.vm_hardware(&actor, &first.id).await.unwrap();
    assert_eq!(first.devices[0].bytes_up, 12);
    assert_eq!(first.devices[0].attachments.len(), 1);
    let catalog = runtime
        .hardware_device(&actor, &grant.device.to_string())
        .await
        .unwrap();
    assert_eq!(catalog.bytes_up, 46);
}

#[tokio::test]
async fn denied_samples_are_bounded_while_host_byte_counters_keep_every_operation() {
    use firemage_hardware_broker::{HardwareActivity, HardwareSink};
    let (_dir, runtime, _, owner, _) = fixture().await;
    let vm = vm(&runtime, &owner, "monitor").await;
    let grant = grant(&runtime, &owner, &vm.id).await;
    firemage_queries::update_vm_hardware(
        &runtime.db,
        &owner,
        &vm.id,
        &HardwareUpdate {
            revision: 1,
            desired: HardwareGrants {
                grants: vec![grant.clone()],
                recording: true,
            },
        },
        &HardwareEndpoints {
            usbmuxd: Some(23001),
            bluetooth: None,
        },
        false,
    )
    .await
    .unwrap();
    let writer = super::monitoring::EventWriter::new(runtime.db.clone(), owner.clone());
    let sink = super::monitoring::Sink::new(
        &runtime,
        vm.id.parse().unwrap(),
        None,
        2,
        Some(&writer),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
    );
    for port in 1..=100 {
        sink.record(HardwareActivity {
            device_id: Some(grant.device),
            method: HardwareMethod::Usbmuxd,
            operation: HardwareOperation::Connect,
            port: Some(port),
            verdict: HardwareVerdict::Denied,
            started_at_ms: 1,
            duration_ms: 0,
            bytes_up: 3,
            bytes_down: 2,
        });
    }
    writer.shutdown().await;
    let page = firemage_queries::hardware_events(
        &runtime.db,
        &owner,
        &HardwareEventFilter {
            vm: Some(vm.id.parse().unwrap()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.events.len(), 1);
    let counts = runtime.hardware.device_counts.lock().unwrap();
    let counts = counts.get(&(vm.id, grant.device)).unwrap();
    assert_eq!(counts.up.load(Ordering::Relaxed), 300);
    assert_eq!(counts.down.load(Ordering::Relaxed), 200);
}

#[tokio::test]
async fn counters_measure_actual_guest_bytes_and_preserve_half_close() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (server, _) = listener.accept().await.unwrap();
    let counts = std::sync::Arc::new(super::state::Counts::default());
    let mut measured = super::relay::Measured::new(server, counts.clone());
    let transfer = tokio::spawn(async move {
        let mut payload = Vec::new();
        measured.read_to_end(&mut payload).await.unwrap();
        assert_eq!(payload, b"host-counted\0\xff");
        measured.write_all(b"after-half-close\0\xff").await.unwrap();
        measured.shutdown().await.unwrap();
    });
    client.write_all(b"host-counted\0\xff").await.unwrap();
    client.shutdown().await.unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).await.unwrap();
    transfer.await.unwrap();
    assert_eq!(reply, b"after-half-close\0\xff");
    assert_eq!(counts.up.load(Ordering::Relaxed), 14);
    assert_eq!(counts.down.load(Ordering::Relaxed), 18);
}

#[tokio::test]
async fn stopped_vm_edit_rejects_reserved_port_before_creating_inline_policy() {
    let (_dir, runtime, _, owner, _) = fixture().await;
    let network = runtime.create_network(&owner, serde_json::from_value(json!({"name":"private","subnet":"10.247.92.0/24","gateway":"10.247.92.1","policy":{"mode":"firemage-only"}})).unwrap()).await.unwrap();
    let definition: VmSpec = serde_json::from_value(json!({"name":"port-owner","network":{"network":network.id,"address":"10.247.92.2","mac":"02:00:00:00:00:55"}})).unwrap();
    let row = runtime.define(&owner, definition.clone()).await.unwrap();
    grant(&runtime, &owner, &row.id).await;
    let mut edit = definition;
    edit.egress = Some(serde_json::from_value(json!({"http":{"port":23001,"rules":[]}})).unwrap());
    let before = firemage_queries::egress_policies(&runtime.db, Some(&owner))
        .await
        .unwrap()
        .len();
    let error = runtime.update(&owner, &row.id, edit).await.unwrap_err();
    assert!(
        error.to_string().contains("reserved hardware endpoint"),
        "{error}"
    );
    assert_eq!(
        firemage_queries::egress_policies(&runtime.db, Some(&owner))
            .await
            .unwrap()
            .len(),
        before
    );
}

#[tokio::test]
async fn shared_policy_cannot_reuse_a_stopped_vms_hardware_reservation() {
    let (_dir, runtime, _, owner, _) = fixture().await;
    let network = runtime.create_network(&owner, serde_json::from_value(json!({"name":"shared-private","subnet":"10.247.93.0/24","gateway":"10.247.93.1","policy":{"mode":"firemage-only"}})).unwrap()).await.unwrap();
    let policy = runtime
        .create_egress_policy(
            &owner,
            serde_json::from_value(
                json!({"alias":"shared","policy":{"http":{"port":3128,"rules":[]}}}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let definition: VmSpec = serde_json::from_value(json!({"name":"shared-owner","network":{"network":network.id,"address":"10.247.93.2","mac":"02:00:00:00:00:56"},"egress_policy":policy.id})).unwrap();
    let row = runtime.define(&owner, definition).await.unwrap();
    grant(&runtime, &owner, &row.id).await;
    let mut changed: EgressPolicyInput = serde_json::from_value(json!({"alias":"shared","policy":{"http":{"port":3128,"rules":[]},"tunnels":[{"name":"database","connection":{"route":{"mode":"direct"},"dns":"server"},"listen_port":23001,"target_host":"db.example.test","target_port":5432}]}})).unwrap();
    changed.alias = "changed".into();
    let error = runtime
        .update_egress_policy(
            &owner,
            &policy.id,
            EgressPolicyUpdate {
                revision: policy.revision as u64,
                input: changed,
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("reserved hardware endpoint"),
        "{error}"
    );
    let current = firemage_queries::egress_policy(&runtime.db, &owner, &policy.id)
        .await
        .unwrap();
    assert_eq!(current.revision, policy.revision);
    assert_eq!(current.alias, policy.alias);
}
