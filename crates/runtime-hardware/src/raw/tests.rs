use super::feedback::Failure;
use crate::tests::TestRuntime;
use firemage_wire::HardwareState;
use sea_orm::{ActiveModelTrait, IntoActiveModel};
use std::time::Instant;
use uuid::Uuid;

#[tokio::test]
async fn deleted_vm_feedback_does_not_hide_a_retained_recovery_journal() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = TestRuntime::new(db, Default::default());
    let vm = Uuid::new_v4().to_string();
    let other = Uuid::new_v4().to_string();
    let grant = Uuid::new_v4();
    let device = Uuid::new_v4();
    for id in [&vm, &other] {
        runtime.hardware.raw.failures.lock().unwrap().insert(
            (id.clone(), grant),
            Failure {
                device,
                reason: "held by a pending lease".into(),
                at: Instant::now(),
            },
        );
        runtime
            .hardware
            .raw
            .seen
            .lock()
            .unwrap()
            .insert((id.clone(), grant));
    }
    let lease = firemage_orm::hardware_usb_leases::Model {
        id: Uuid::new_v4().to_string(),
        physical_key: format!("{}:1-1", Uuid::new_v4()),
        owner_id: Uuid::new_v4().to_string(),
        vm_id: vm.clone(),
        grant_id: grant.to_string(),
        device_id: device.to_string(),
        run_id: None,
        generation: 1,
        record: "{}".into(),
        stage: "recovery-pending".into(),
        error: Some("original interface driver did not return".into()),
        updated_at_ms: 0,
    };
    lease
        .clone()
        .into_active_model()
        .insert(&runtime.host.db)
        .await
        .unwrap();
    let expected = Some((
        HardwareState::Unavailable,
        "original interface driver did not return".into(),
    ));
    assert_eq!(
        runtime.hardware().raw_device_status(None, device).await,
        expected
    );
    runtime.hardware().forget_hardware_counts(&vm).await;
    assert_eq!(
        runtime.hardware().raw_device_status(None, device).await,
        expected
    );
    assert_eq!(
        firemage_queries::usb_leases(&runtime.host.db)
            .await
            .unwrap(),
        vec![lease]
    );
    let failures = runtime.hardware.raw.failures.lock().unwrap();
    assert_eq!(failures.len(), 1);
    assert!(failures.contains_key(&(other.clone(), grant)));
    let history = runtime.hardware.raw.seen.lock().unwrap();
    assert_eq!(history.len(), 1);
    assert!(history.contains(&(other, grant)));
}

fn recovery_row() -> firemage_orm::hardware_usb_leases::Model {
    use firemage_hardware_usbip::{
        DeviceKey, DriverBinding, SavedUsbfsDevice, UsbWorkerIdentity, UsbfsNodeIdentity,
        UsbfsPortIdentity,
    };
    let boot = Uuid::new_v4();
    let id = Uuid::new_v4();
    let key = DeviceKey {
        boot,
        bus_id: "3-1".into(),
        bus: 3,
        device: 2,
        inode: 91,
        filesystem: 7,
        descriptor_sha256: "a".repeat(64),
        serial: Some("fixture".into()),
    };
    let device = SavedUsbfsDevice {
        key: key.clone(),
        configuration: 0,
        alternates: vec![],
        bindings: vec![DriverBinding {
            interface: None,
            driver: Some("usb".into()),
        }],
        repair: None,
        port: UsbfsPortIdentity {
            parent: UsbfsNodeIdentity {
                boot,
                path: "platform/usb3".into(),
                bus: 3,
                device: 1,
                inode: 90,
                filesystem: 7,
                descriptor_sha256: "b".repeat(64),
            },
            port: 1,
        },
    };
    let journal = super::journal::Journal::new(
        device,
        UsbWorkerIdentity {
            boot,
            lease: id,
            parent: "absent-previous-host-usb".into(),
            inode: 92,
            filesystem: 9,
        },
    );
    firemage_orm::hardware_usb_leases::Model {
        id: id.to_string(),
        physical_key: crate::claims::physical_key(&key),
        owner_id: Uuid::new_v4().to_string(),
        vm_id: Uuid::new_v4().to_string(),
        grant_id: Uuid::new_v4().to_string(),
        device_id: Uuid::new_v4().to_string(),
        run_id: None,
        generation: 1,
        record: serde_json::to_string(&journal).unwrap(),
        stage: "attached".into(),
        error: None,
        updated_at_ms: 0,
    }
}

#[test]
fn raw_journal_checks_transport_and_every_recovery_scope() {
    let original = recovery_row();
    super::journal::Journal::read(&original).unwrap();
    for (pointer, replacement) in [
        ("/transport", serde_json::json!("kernel-usbip-v1")),
        ("/workers/lease", serde_json::json!(Uuid::new_v4())),
        ("/workers/boot", serde_json::json!(Uuid::new_v4())),
        ("/device/key/bus_id", serde_json::json!("3-2")),
        ("/workers/parent", serde_json::json!("../another-service")),
    ] {
        let mut row = original.clone();
        let mut record: serde_json::Value = serde_json::from_str(&row.record).unwrap();
        *record.pointer_mut(pointer).unwrap() = replacement;
        row.record = record.to_string();
        assert!(super::journal::Journal::read(&row).is_err(), "{pointer}");
    }
    let mut row = original;
    let record: serde_json::Value = serde_json::from_str(&row.record).unwrap();
    row.record = record["device"].to_string();
    assert!(super::journal::Journal::read(&row).is_err());
}

#[tokio::test]
async fn previous_boot_journal_retires_without_opening_saved_device_or_group() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = TestRuntime::new(db, Default::default());
    let row = recovery_row();
    row.clone()
        .into_active_model()
        .insert(&runtime.host.db)
        .await
        .unwrap();
    runtime.hardware().retry_raw_recovery().await.unwrap();
    assert!(
        firemage_queries::usb_leases(&runtime.host.db)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(runtime.hardware.raw.owners.lock().unwrap().is_empty());
    assert_eq!(runtime.hardware.raw.permits.available_permits(), 16);
}

#[tokio::test]
async fn incompatible_journal_is_preserved_without_reinterpretation() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = TestRuntime::new(db, Default::default());
    let mut row = recovery_row();
    let record: serde_json::Value = serde_json::from_str(&row.record).unwrap();
    row.record = record["device"].to_string();
    row.clone()
        .into_active_model()
        .insert(&runtime.host.db)
        .await
        .unwrap();
    assert!(
        runtime
            .hardware()
            .retry_raw_recovery()
            .await
            .unwrap_err()
            .to_string()
            .contains("incompatible")
    );
    assert_eq!(
        firemage_queries::usb_leases(&runtime.host.db)
            .await
            .unwrap(),
        vec![row]
    );
    assert!(runtime.hardware.raw.owners.lock().unwrap().is_empty());
}

#[tokio::test]
async fn either_worker_exit_cancels_pending_pair_startup_and_fences_authority() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use tokio_util::sync::CancellationToken;
    for failed_before_watch in [false, true] {
        let worker = CancellationToken::new();
        let pair = CancellationToken::new();
        let alive = Arc::new(AtomicBool::new(true));
        let fenced = Arc::new(AtomicBool::new(false));
        if failed_before_watch {
            worker.cancel();
        }
        let fence = fenced.clone();
        let watcher = super::workers::supervise_pair(
            worker.clone().cancelled_owned(),
            pair.clone(),
            alive.clone(),
            move || {
                fence.store(true, Ordering::Release);
            },
        );
        let pending_startup = pair.child_token();
        if !failed_before_watch {
            tokio::task::yield_now().await;
            assert!(!watcher.is_finished());
        }
        worker.cancel();
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            pending_startup.cancelled(),
        )
        .await
        .unwrap();
        watcher.await.unwrap();
        assert!(!alive.load(Ordering::Acquire));
        assert!(fenced.load(Ordering::Acquire));
        assert!(pair.is_cancelled());
    }
}

#[test]
fn final_owner_reaper_retains_resources_after_runtime_shutdown_until_workers_exit() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    struct Authority(Arc<AtomicBool>);
    impl Drop for Authority {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let released = Arc::new(AtomicBool::new(false));
    let authority = Arc::new(Authority(released.clone()));
    let (started_tx, started_rx) = mpsc::channel();
    let (exit_tx, exit_rx) = mpsc::channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        super::reaper::retain_until(authority.clone(), move |_| {
            started_tx.send(()).unwrap();
            exit_rx.recv().unwrap();
        });
    });
    drop(authority);
    drop(runtime);
    started_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap();
    assert!(!released.load(Ordering::Acquire));
    exit_tx.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while !released.load(Ordering::Acquire) {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
