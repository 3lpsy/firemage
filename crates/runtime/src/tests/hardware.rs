use crate::Runtime;
use firemage_wire::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serde_json::json;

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
async fn owner_can_withdraw_offline_but_cannot_expand_and_reservation_survives() {
    let (_dir, runtime, admin, owner, other) = fixture().await;
    let vm = vm(&runtime, &owner, "owner-vm").await;
    let attached = grant(&runtime, &owner, &vm.id).await;
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    let stranger = runtime.hardware().hardware_actor(&other).await.unwrap();
    assert!(
        runtime
            .hardware()
            .vm_hardware(&stranger, &vm.id)
            .await
            .is_err()
    );
    assert!(
        runtime
            .hardware()
            .hardware_device(&stranger, &attached.device.to_string())
            .await
            .is_err()
    );
    let mut changed = attached.clone();
    changed.id = uuid::Uuid::new_v4();
    assert!(
        runtime
            .hardware()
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
        .hardware()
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
    assert!(!runtime.hardware.is_started());
    assert!(
        runtime
            .hardware()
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
            .hardware()
            .ensure_hardware_ports(&vm.id, Some(&policy))
            .await
            .is_err()
    );
    let admin = runtime.hardware().hardware_actor(&admin).await.unwrap();
    assert!(
        runtime
            .hardware()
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
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    runtime
        .hardware()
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
    runtime.hardware().recover_hardware().await.unwrap();
    let state = runtime
        .hardware()
        .vm_hardware(&actor, &vm.id)
        .await
        .unwrap();
    assert_eq!(state.endpoints.usbmuxd, Some(23001));
    assert!(!state.pending);
    assert!(state.error.is_none());
    assert!(!runtime.egress_pending(&vm.id).exists());
    assert!(!runtime.hardware.is_started());
}

#[tokio::test]
async fn disabled_inventory_starts_no_backend_task_or_listener() {
    let (_dir, runtime, admin, _, _) = fixture().await;
    let actor = runtime.hardware().hardware_actor(&admin).await.unwrap();
    runtime.hardware().activate_hardware().await.unwrap();
    assert!(!runtime.hardware.is_started());
    let inventory = runtime.hardware().hardware_inventory(&actor).await.unwrap();
    assert!(inventory.observations.is_empty());
    assert!(
        inventory
            .capabilities
            .iter()
            .all(|capability| capability.state == HardwareState::Disabled)
    );
    assert!(!runtime.hardware.is_reconciling().await);
    assert!(!runtime.hardware.is_attached().await);
    assert!(runtime.egress.get().is_none());
    assert!(
        runtime
            .hardware()
            .stop_hardware_discovery(&actor, &uuid::Uuid::new_v4().to_string())
            .await
            .is_ok()
    );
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

#[tokio::test]
async fn startup_recovery_leaves_a_pending_quarantine_cause_alone() {
    let (_dir, runtime, _, owner, _) = fixture().await;
    let vm = vm(&runtime, &owner, "fenced").await;
    grant(&runtime, &owner, &vm.id).await;
    let unproven = crate::network_recovery::QuarantineCause::Unproven.marker();
    runtime.mark_egress_pending_as(&vm.id, unproven).unwrap();
    runtime.hardware().recover_hardware().await.unwrap();
    // Rewriting the marker would turn a quarantine that heals by itself into a refuted one.
    assert_eq!(
        std::fs::read(runtime.egress_pending(&vm.id)).unwrap(),
        unproven
    );
}

mod guest_agent;

mod host_endpoint;
