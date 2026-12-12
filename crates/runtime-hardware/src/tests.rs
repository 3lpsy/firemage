use crate::{Hardware, HardwareBroker};
use firemage_runtime_test_support::TestHost;
use firemage_wire::*;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
use serde_json::json;
use std::sync::atomic::Ordering;

/// The runtime's hardware state over a `TestHost`.
pub(crate) struct TestRuntime {
    pub(crate) host: TestHost,
    pub(crate) hardware: Hardware,
}
impl TestRuntime {
    pub(crate) fn new(
        db: firemage_queries::DatabaseConnection,
        config: firemage_config::Server,
    ) -> Self {
        Self {
            host: TestHost::new(db, config),
            hardware: Hardware::default(),
        }
    }
    pub(crate) fn hardware(&self) -> HardwareBroker<'_> {
        HardwareBroker::new(&self.host, &self.hardware)
    }
}

async fn fixture() -> (tempfile::TempDir, TestRuntime, String, String, String) {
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
    let runtime = TestRuntime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    (directory, runtime, admin, owner, other)
}
async fn vm(runtime: &TestRuntime, owner: &str, name: &str) -> firemage_orm::vms::Model {
    firemage_queries::insert_vm(
        &runtime.host.db,
        owner,
        name,
        json!({"name":name}).to_string(),
        format!("/tmp/{name}.sock"),
    )
    .await
    .unwrap()
}
async fn grant(runtime: &TestRuntime, owner: &str, vm: &str) -> HardwareGrant {
    let device = firemage_queries::insert_hardware_device(
        &runtime.host.db,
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
        &runtime.host.db,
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
    let actor = runtime.hardware().hardware_actor(&admin).await.unwrap();
    let another = TestRuntime::new(runtime.host.db.clone(), runtime.host.config.clone());
    assert!(another.hardware().hardware_inventory(&actor).await.is_err());
    let mut user = firemage_queries::user(&runtime.host.db, &admin)
        .await
        .unwrap()
        .into_active_model();
    user.admin = Set(false);
    user.update(&runtime.host.db).await.unwrap();
    assert!(
        runtime
            .hardware()
            .ensure_hardware_administrator(&actor)
            .await
            .is_err()
    );
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    let mut user = firemage_queries::user(&runtime.host.db, &owner)
        .await
        .unwrap()
        .into_active_model();
    user.disabled = Set(true);
    user.update(&runtime.host.db).await.unwrap();
    assert!(runtime.hardware().hardware_inventory(&actor).await.is_err());
    assert!(runtime.hardware().hardware_actor(&owner).await.is_err());
}

#[tokio::test]
async fn local_authority_requires_the_engine_lock_and_keeps_direct_owner_disabled() {
    let (directory, runtime, _, _, _) = fixture().await;
    let owner = firemage_queries::ensure_direct_owner(&runtime.host.db)
        .await
        .unwrap()
        .id;
    assert!(runtime.hardware().hardware_actor(&owner).await.is_err());
    let path = directory.path().join("server.lock");
    let lock = firemage_runtime_host::DataDirectoryLock::new(std::fs::File::create(&path).unwrap());
    lock.file().try_lock().unwrap();
    let actor = runtime
        .hardware()
        .hardware_actor_for_locked_engine(&owner, &lock)
        .await
        .unwrap();
    drop(lock);
    assert!(std::fs::File::open(&path).unwrap().try_lock().is_err());
    assert!(
        runtime
            .hardware()
            .is_hardware_administrator(&actor)
            .await
            .unwrap()
    );
    let wrong = firemage_runtime_host::DataDirectoryLock::new(tempfile::tempfile().unwrap());
    assert!(
        runtime
            .hardware()
            .hardware_actor_for_locked_engine(&owner, &wrong)
            .await
            .is_err()
    );
    let row = firemage_queries::user(&runtime.host.db, &owner)
        .await
        .unwrap();
    assert!(row.disabled && !row.admin && row.password_hash.is_none());
    drop(actor);
    std::fs::File::open(&path).unwrap().try_lock().unwrap();
}

#[tokio::test]
async fn owner_change_clears_authority_and_counts_but_retains_endpoint_and_id_high_water() {
    let (_dir, runtime, _, owner, other) = fixture().await;
    let row = vm(&runtime, &owner, "transfer").await;
    grant(&runtime, &owner, &row.id).await;
    firemage_queries::allocate_usbmuxd_ids(&runtime.host.db, &owner, &row.id, 3)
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
    let changed = changed.update(&runtime.host.db).await.unwrap();
    runtime.hardware().reconcile_hardware_vm(&changed).await;
    let row = firemage_queries::hardware_row(&runtime.host.db, &changed.id)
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
        &runtime.host.db,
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
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    let first = runtime
        .hardware()
        .vm_hardware(&actor, &first.id)
        .await
        .unwrap();
    assert_eq!(first.devices[0].bytes_up, 12);
    assert_eq!(first.devices[0].attachments.len(), 1);
    let catalog = runtime
        .hardware()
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
        &runtime.host.db,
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
    let writer = super::monitoring::EventWriter::new(runtime.host.db.clone(), owner.clone());
    let sink = super::monitoring::Sink::new(
        &runtime.hardware(),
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
        &runtime.host.db,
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
async fn a_refused_grant_update_reaches_only_the_owned_vms_log() {
    let (_dir, runtime, _, owner, other) = fixture().await;
    let row = vm(&runtime, &owner, "logged").await;
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    let stale = HardwareUpdate {
        revision: 5,
        desired: HardwareGrants::default(),
    };
    let stranger = runtime.hardware().hardware_actor(&other).await.unwrap();
    assert!(
        runtime
            .hardware()
            .update_hardware(&stranger, &row.id, stale.clone())
            .await
            .is_err()
    );
    assert!(recorded.for_vm(&row.id).is_empty());
    let actor = runtime.hardware().hardware_actor(&owner).await.unwrap();
    assert!(
        runtime
            .hardware()
            .update_hardware(&actor, &row.id, stale)
            .await
            .is_err()
    );
    assert_eq!(
        recorded.for_vm(&row.id),
        [(
            firemage_vm_log_layer::VmLogSource::Hardware,
            "hardware grant update refused".to_owned()
        )]
    );
}
