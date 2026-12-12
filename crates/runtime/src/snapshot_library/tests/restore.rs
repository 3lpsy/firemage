use super::super::{compatibility, restore_files::DiskSwap};
use firemage_wire::{SnapshotFile, SnapshotManifest, VmSpec};
use serde_json::{Value, json};

fn manifest() -> SnapshotManifest {
    let spec = serde_json::from_value(json!({"name":"source"})).unwrap();
    SnapshotManifest {
        version: 1,
        source_vm_name: "source".into(),
        architecture: std::env::consts::ARCH.into(),
        firecracker_version: "1.16.1".into(),
        spec,
        network: None,
        gateway_mac: None,
        files: ["state.bin", "memory.bin", "kernel", "rootfs.ext4"]
            .into_iter()
            .map(|name| {
                (
                    name.into(),
                    SnapshotFile {
                        size_bytes: 1,
                        sha256: "a".repeat(64),
                    },
                )
            })
            .collect(),
    }
}
fn config(spec: &VmSpec) -> Value {
    json!({"boot-source":{"kernel_image_path":"/resources/kernel"},"machine-config":{"vcpu_count":spec.vcpus,"mem_size_mib":spec.memory_mib,"smt":false,"huge_pages":"None"},"drives":[{"drive_id":"rootfs","path_on_host":"/resources/rootfs.ext4","is_read_only":false,"is_root_device":true}],"network-interfaces":[]})
}

#[test]
fn restore_allows_names_and_app_changes_but_rejects_hardware_network_mismatch() {
    let manifest = manifest();
    let mut target = manifest.spec.clone();
    target.name = "different-name".into();
    target.environment.insert(
        "NEW".into(),
        serde_json::from_value(json!("value")).unwrap(),
    );
    target.terminal = true;
    compatibility::ensure_target(&manifest, &target).unwrap();
    target.vcpus += 1;
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
    target.vcpus -= 1;
    target.memory_mib += 1;
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
    target.memory_mib -= 1;
    target.network = Some(
        serde_json::from_value(
            json!({"network":"isolated","address":"10.1.0.2","mac":"02:00:00:00:00:01"}),
        )
        .unwrap(),
    );
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
}

#[test]
fn restore_rejects_a_root_larger_than_the_target_definition() {
    let mut saved = manifest();
    saved.spec.rootfs = Some(
        serde_json::from_value(json!({
            "kind":"oci", "image":"example.test/root:1", "size_mib":4096
        }))
        .unwrap(),
    );
    saved.files.get_mut("rootfs.ext4").unwrap().size_bytes = 4096 * 1024 * 1024;
    let mut target = saved.spec.clone();
    let Some(firemage_wire::Asset::Oci { size_mib, .. }) = &mut target.rootfs else {
        unreachable!()
    };
    *size_mib = 2048;
    assert!(compatibility::ensure_target(&saved, &target).is_err());
    target.rootfs = saved.spec.rootfs.clone();
    compatibility::ensure_target(&saved, &target).unwrap();
    let Some(firemage_wire::Asset::Oci { size_mib, .. }) = &mut target.rootfs else {
        unreachable!()
    };
    *size_mib = 8192;
    compatibility::ensure_target(&saved, &target).unwrap();
}

#[test]
fn library_restore_keeps_mount_identity_across_next_boot_startup_edits() {
    let mut manifest = manifest();
    manifest.spec.mounts = vec![
        serde_json::from_value(json!({
            "mount_id":uuid::Uuid::new_v4().to_string(), "guest_path":"/workspace"
        }))
        .unwrap(),
    ];
    manifest.files.insert(
        "mounts-frozen".into(),
        SnapshotFile {
            size_bytes: 32,
            sha256: "a".repeat(64),
        },
    );
    let mut target = manifest.spec.clone();
    target.mounts[0].startup = firemage_mount_types::MountStartup::Blocking;
    compatibility::ensure_target(&manifest, &target).unwrap();
    target.mounts[0].guest_path = "/replacement".into();
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
    target.mounts[0].guest_path = "/workspace".into();
    target.mounts[0].permissions.uid = Some(1000);
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
    target.mounts.clear();
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
}

#[test]
fn actual_devices_must_use_exact_managed_disks_and_supported_nics() {
    let spec = manifest().spec;
    let valid = config(&spec);
    compatibility::ensure_config(&valid, &spec).unwrap();
    for (field, value) in [
        ("vsock", json!({"guest_cid":3})),
        ("balloon", json!({})),
        ("pmem", json!([{}])),
    ] {
        let mut changed = valid.clone();
        changed[field] = value;
        assert!(
            compatibility::ensure_config(&changed, &spec).is_err(),
            "{field}"
        );
    }
    let mut changed = valid.clone();
    changed["drives"][0]["path_on_host"] = json!("/etc/shadow");
    assert!(compatibility::ensure_config(&changed, &spec).is_err());
    let mut changed = valid.clone();
    changed["drives"]
        .as_array_mut()
        .unwrap()
        .push(valid["drives"][0].clone());
    assert!(compatibility::ensure_config(&changed, &spec).is_err());
    let mut changed = valid.clone();
    changed["network-interfaces"] =
        json!([{"iface_id":"unexpected","guest_mac":"02:00:00:00:00:01"}]);
    assert!(compatibility::ensure_config(&changed, &spec).is_err());
    let mut changed = valid;
    changed["drives"].as_array_mut().unwrap().push(json!({"drive_id":"seed","path_on_host":"/resources/seed.ext4","is_read_only":true,"is_root_device":false}));
    compatibility::ensure_config(&changed, &spec).unwrap();
    changed["drives"][1]["is_read_only"] = json!(false);
    assert!(compatibility::ensure_config(&changed, &spec).is_err());
}

#[test]
fn failed_restore_rolls_back_disks_and_preserves_logs() {
    let directory = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir_in(directory.path()).unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"original root").unwrap();
    std::fs::write(directory.path().join("seed.ext4"), b"original seed").unwrap();
    std::fs::write(
        directory.path().join("rootfs-generation"),
        b"original generation",
    )
    .unwrap();
    std::fs::write(directory.path().join("rootfs.ext4-resize"), []).unwrap();
    std::fs::write(directory.path().join("serial.log"), b"serial history").unwrap();
    std::fs::write(
        directory.path().join("firecracker.log"),
        b"diagnostic history",
    )
    .unwrap();
    std::fs::write(staged.path().join("rootfs.ext4"), b"restored root").unwrap();
    std::fs::write(staged.path().join("kernel"), b"restored kernel").unwrap();
    let mut swap = DiskSwap::install(directory.path(), staged.path(), &manifest()).unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"restored root"
    );
    assert!(!directory.path().join("seed.ext4").exists());
    let generation = std::fs::read_to_string(directory.path().join("rootfs-generation")).unwrap();
    uuid::Uuid::parse_str(&generation).unwrap();
    assert!(!directory.path().join("rootfs.ext4-resize").exists());
    swap.rollback().unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("rootfs-generation")).unwrap(),
        b"original generation"
    );
    assert!(directory.path().join("rootfs.ext4-resize").exists());
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"original root"
    );
    assert_eq!(
        std::fs::read(directory.path().join("seed.ext4")).unwrap(),
        b"original seed"
    );
    assert!(!directory.path().join("kernel").exists());
    assert_eq!(
        std::fs::read(directory.path().join("serial.log")).unwrap(),
        b"serial history"
    );
    super::super::preserve_diagnostics(directory.path()).unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("firecracker.log.before-restore")).unwrap(),
        b"diagnostic history"
    );
}

#[test]
fn preserve_diagnostics_keeps_one_copy_and_removes_legacy_files() {
    let directory = tempfile::tempdir().unwrap();
    let names = ["firecracker.log", "firecracker-stderr.log"];
    for name in names {
        std::fs::write(directory.path().join(name), b"first").unwrap();
        for suffix in ["a", "b"] {
            let legacy = directory
                .path()
                .join(format!("{name}.before-restore-{suffix}"));
            std::fs::write(legacy, b"legacy").unwrap();
        }
    }
    super::super::preserve_diagnostics(directory.path()).unwrap();
    for name in names {
        std::fs::write(directory.path().join(name), b"second").unwrap();
    }
    super::super::preserve_diagnostics(directory.path()).unwrap();
    let mut preserved: Vec<String> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|entry| entry.contains("before-restore"))
        .collect();
    preserved.sort();
    assert_eq!(
        preserved,
        [
            "firecracker-stderr.log.before-restore",
            "firecracker.log.before-restore"
        ]
    );
    for name in names {
        assert!(!directory.path().join(name).exists());
        assert_eq!(
            std::fs::read(directory.path().join(format!("{name}.before-restore"))).unwrap(),
            b"second"
        );
    }
}

#[test]
fn capture_bundles_an_initrd_only_while_the_spec_uses_one() {
    let mut spec = manifest().spec;
    assert!(!super::super::capture::optional_files(&spec).contains(&"initrd"));
    spec.initrd = serde_json::from_value(
        json!({"kind":"remote","url":"https://example.com/initrd","sha256":"0".repeat(64)}),
    )
    .unwrap();
    assert!(super::super::capture::optional_files(&spec).contains(&"initrd"));
}

#[test]
fn library_restore_launches_under_the_target_limits() {
    let mut snapshot = manifest().spec;
    snapshot.rootfs = Some(
        serde_json::from_value(json!({
            "kind":"oci", "image":"example.test/agent:1", "size_mib":32768
        }))
        .unwrap(),
    );
    let mut target = snapshot.clone();
    target.rootfs = Some(
        serde_json::from_value(json!({
            "kind":"oci", "image":"example.test/agent:1", "size_mib":65536
        }))
        .unwrap(),
    );
    target.security.pids_max = 32;
    target.security.open_files = 64;
    target.security.cpu_percent = Some(50);
    target.terminal = !snapshot.terminal;
    let launch = super::super::restore::launch_spec(&snapshot, &target);
    assert_eq!(
        serde_json::to_value(&launch.rootfs).unwrap(),
        serde_json::to_value(&snapshot.rootfs).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&launch.security).unwrap(),
        serde_json::to_value(&target.security).unwrap()
    );
    assert_eq!(launch.terminal, target.terminal);
    assert_eq!(launch.drives.len(), snapshot.drives.len());
}

#[test]
fn crashed_restore_swap_rolls_back_from_its_journal() {
    let directory = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir_in(directory.path()).unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"original root").unwrap();
    std::fs::write(directory.path().join("seed.ext4"), b"original seed").unwrap();
    std::fs::write(staged.path().join("rootfs.ext4"), b"restored root").unwrap();
    std::fs::write(staged.path().join("kernel"), b"restored kernel").unwrap();
    // The daemon dies holding the swap: neither rollback nor commit runs.
    let backup = DiskSwap::install(directory.path(), staged.path(), &manifest())
        .unwrap()
        .backup
        .clone();
    DiskSwap::recover(directory.path(), &backup).unwrap();
    let read = |name: &str| std::fs::read(directory.path().join(name)).unwrap();
    assert_eq!(read("rootfs.ext4"), b"original root");
    assert_eq!(read("seed.ext4"), b"original seed");
    assert!(!directory.path().join("kernel").exists());
    assert!(!backup.exists());
}

#[test]
fn failed_restore_commit_remains_rollbackable_but_committed_disks_do_not() {
    let directory = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir_in(directory.path()).unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"original").unwrap();
    std::fs::write(staged.path().join("rootfs.ext4"), b"restored").unwrap();
    std::fs::write(staged.path().join("kernel"), b"kernel").unwrap();
    let mut swap = DiskSwap::install(directory.path(), staged.path(), &manifest()).unwrap();
    let occupied = directory.path().join("restore-committed-occupied");
    std::fs::write(&occupied, b"prevents directory rename").unwrap();
    assert!(swap.commit_to(&occupied).is_err());
    assert!(!swap.is_committed());
    swap.rollback().unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"original"
    );

    std::fs::write(staged.path().join("rootfs.ext4"), b"restored").unwrap();
    std::fs::write(staged.path().join("kernel"), b"kernel").unwrap();
    let mut swap = DiskSwap::install(directory.path(), staged.path(), &manifest()).unwrap();
    swap.commit().unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"later write").unwrap();
    assert!(swap.is_committed());
    assert!(swap.rollback().is_err());
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"later write"
    );
}

#[test]
fn interrupted_rollback_keeps_originals_already_restored() {
    let directory = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir_in(directory.path()).unwrap();
    std::fs::write(directory.path().join("initrd"), b"original initrd").unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"original root").unwrap();
    std::fs::write(staged.path().join("rootfs.ext4"), b"restored root").unwrap();
    std::fs::write(staged.path().join("kernel"), b"restored kernel").unwrap();
    let mut swap = DiskSwap::install(directory.path(), staged.path(), &manifest()).unwrap();
    let backup = swap.backup.clone();
    // Root is restored first; an occupied initrd destination then interrupts rollback.
    std::fs::create_dir(directory.path().join("initrd")).unwrap();
    assert!(swap.rollback().is_err());
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"original root"
    );
    drop(swap);
    std::fs::remove_dir(directory.path().join("initrd")).unwrap();
    DiskSwap::recover(directory.path(), &backup).unwrap();
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"original root"
    );
    assert_eq!(
        std::fs::read(directory.path().join("initrd")).unwrap(),
        b"original initrd"
    );
    assert!(!directory.path().join("kernel").exists());
    assert!(!backup.exists());
}

#[tokio::test]
async fn startup_recovery_rolls_back_dead_restores_and_removes_stages() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"restored"})).unwrap(),
        )
        .await
        .unwrap();
    let vm_dir = runtime.directory(&vm.id);
    let stage = vm_dir.join("restore-stage-abc123");
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::write(stage.join("memory.bin"), b"memory").unwrap();
    std::fs::write(vm_dir.join("rootfs.ext4"), b"original").unwrap();
    std::fs::write(stage.join("rootfs.ext4"), b"restored").unwrap();
    std::fs::write(stage.join("kernel"), b"kernel").unwrap();
    let backup = DiskSwap::install(&vm_dir, &stage, &manifest())
        .unwrap()
        .backup
        .clone();
    // A committed cleanup can leave only some old files; these must never be restored.
    let committed = vm_dir.join("restore-committed-interrupted");
    std::fs::create_dir(&committed).unwrap();
    std::fs::write(committed.join("rootfs.ext4"), b"obsolete backup").unwrap();
    std::fs::write(committed.join(".installed"), b"rootfs.ext4").unwrap();
    runtime.recover_snapshot_work().await.unwrap();
    assert_eq!(
        std::fs::read(vm_dir.join("rootfs.ext4")).unwrap(),
        b"original"
    );
    assert!(!backup.exists() && !stage.exists() && !committed.exists());
}

#[test]
fn interrupted_file_install_recovers_existing_resources() {
    let directory = tempfile::tempdir().unwrap();
    let staged = tempfile::tempdir_in(directory.path()).unwrap();
    std::fs::write(directory.path().join("rootfs.ext4"), b"original").unwrap();
    std::fs::write(staged.path().join("kernel"), b"new kernel").unwrap();
    assert!(DiskSwap::install(directory.path(), staged.path(), &manifest()).is_err());
    assert_eq!(
        std::fs::read(directory.path().join("rootfs.ext4")).unwrap(),
        b"original"
    );
    assert!(!directory.path().join("kernel").exists());
}

#[tokio::test]
async fn uncommitted_restore_blocks_new_writes_and_live_recovery_cannot_commit_it() {
    use firemage_wire::VmAction;
    let root = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "restore-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(root.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"pending"})).unwrap(),
        )
        .await
        .unwrap();
    let directory = runtime.directory(&vm.id);
    std::fs::create_dir_all(&directory).unwrap();
    let stage = tempfile::tempdir_in(&directory).unwrap();
    std::fs::write(directory.join("rootfs.ext4"), b"original").unwrap();
    std::fs::write(stage.path().join("rootfs.ext4"), b"restored").unwrap();
    std::fs::write(stage.path().join("kernel"), b"kernel").unwrap();
    let backup = DiskSwap::install(&directory, stage.path(), &manifest())
        .unwrap()
        .backup;

    let other = firemage_queries::add_user(&runtime.db, "other".into(), None, false, None)
        .await
        .unwrap();
    let error = runtime
        .save_snapshot(&other.id, &vm.id, "foreign")
        .await
        .unwrap_err();
    assert!(error.downcast_ref::<firemage_queries::NotFound>().is_some());
    assert!(
        runtime
            .save_snapshot(&owner, &vm.id, "pending")
            .await
            .unwrap_err()
            .to_string()
            .contains("incomplete snapshot restore")
    );

    // A surviving process is enough to forbid rollback, but cannot establish a committed restore.
    let pid = std::process::id() as i32;
    firemage_queries::set_process(
        &runtime.db,
        &vm.id,
        pid,
        firemage_runtime_process::identity(pid).unwrap(),
    )
    .await
    .unwrap();
    for state in ["unknown", "paused", "running"] {
        let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
            .await
            .unwrap();
        firemage_queries::set_vm_state(&runtime.db, row, state, None, Some(pid))
            .await
            .unwrap();
        runtime.recover_snapshot_work().await.unwrap();
        assert!(backup.exists());
        for action in [
            VmAction::Resume,
            VmAction::Prepare,
            VmAction::start(),
            VmAction::Shutdown,
        ] {
            let error = runtime.action(&owner, &vm.id, action).await.unwrap_err();
            assert!(
                error.to_string().contains("incomplete snapshot restore"),
                "{error:#}"
            );
        }
    }
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    firemage_queries::set_vm_state(&runtime.db, row, "stopped", None, None)
        .await
        .unwrap();
    runtime.recover_snapshot_work().await.unwrap();
    assert!(!backup.exists());
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"original"
    );
    runtime.ensure_no_pending_restore(&vm.id).unwrap();
}

#[tokio::test]
async fn library_disk_installation_never_revalidates_an_old_raw_snapshot() {
    for carried in [None, Some(uuid::Uuid::new_v4().to_string())] {
        let root = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let owner = firemage_queries::add_user(&db, "restore-owner".into(), None, true, None)
            .await
            .unwrap()
            .id;
        let runtime = crate::Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(root.path().into()),
                ..Default::default()
            },
        );
        let vm = runtime
            .define(
                &owner,
                serde_json::from_value(json!({"name":"provenance"})).unwrap(),
            )
            .await
            .unwrap();
        let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
            .await
            .unwrap();
        let directory = runtime.directory(&vm.id);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("rootfs.ext4"), b"original").unwrap();
        let mut bundle = manifest();
        if let Some(generation) = &carried {
            std::fs::write(directory.join("rootfs-generation"), generation).unwrap();
            bundle.files.insert(
                "rootfs-generation".into(),
                SnapshotFile {
                    size_bytes: generation.len() as u64,
                    sha256: "a".repeat(64),
                },
            );
        }
        let state = root.path().join("state");
        let memory = root.path().join("memory");
        std::fs::write(&state, b"state").unwrap();
        std::fs::write(&memory, b"memory").unwrap();
        let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
        runtime.record_snapshot(&row, state, memory).await.unwrap();
        for commit in [false, true] {
            if commit {
                runtime.invalidate_raw_snapshots(&vm.id).unwrap();
                assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
            }
            let stage = tempfile::tempdir_in(&directory).unwrap();
            std::fs::write(stage.path().join("rootfs.ext4"), b"replacement").unwrap();
            std::fs::write(stage.path().join("kernel"), b"kernel").unwrap();
            if let Some(generation) = &carried {
                std::fs::write(stage.path().join("rootfs-generation"), generation).unwrap();
            }
            let mut swap = DiskSwap::install(&directory, stage.path(), &bundle).unwrap();
            assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
            if commit {
                swap.commit().unwrap();
                assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
            } else {
                swap.rollback().unwrap();
                runtime.ensure_snapshot(&row, state, memory).await.unwrap();
            }
        }
        runtime.record_snapshot(&row, state, memory).await.unwrap();
        runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    }
}

#[tokio::test]
async fn restored_network_names_are_owner_scoped_and_preserve_saved_policy() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let source_owner = firemage_queries::add_user(&db, "source-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let target_owner = firemage_queries::add_user(&db, "target-owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let network = json!({"name":"source-network","subnet":"192.0.2.0/24","gateway":"192.0.2.1","policy":{"mode":"firemage-only"}});
    firemage_queries::insert_network(&db, &source_owner, "source-network", network.to_string())
        .await
        .unwrap();
    let mut target_network = network.clone();
    target_network["name"] = json!("target-network");
    let target_row = firemage_queries::insert_network(
        &db,
        &target_owner,
        "target-network",
        target_network.to_string(),
    )
    .await
    .unwrap();
    let runtime = crate::Runtime::new(db.clone(), Default::default());
    let mut saved = manifest();
    saved.network = Some(serde_json::from_value(network).unwrap());
    saved.spec.network = Some(
        serde_json::from_value(
            json!({"network":"source-network","address":"192.0.2.2","mac":"02:aa:00:00:00:02"}),
        )
        .unwrap(),
    );
    let mut target = saved.spec.clone();
    target.network.as_mut().unwrap().network = "target-network".into();
    target.network.as_mut().unwrap().mac = Some("02:AA:00:00:00:02".into());
    compatibility::ensure_target(&saved, &target).unwrap();
    runtime
        .ensure_snapshot_network(&target_owner, &saved, &target)
        .await
        .unwrap();
    assert!(
        runtime
            .ensure_snapshot_network(&source_owner, &saved, &target)
            .await
            .is_err()
    );
    assert!(
        runtime
            .ensure_snapshot_network(&target_owner, &saved, &saved.spec)
            .await
            .is_err()
    );

    firemage_queries::delete_network(&db, &source_owner, "source-network")
        .await
        .unwrap();
    runtime
        .ensure_snapshot_network(&target_owner, &saved, &target)
        .await
        .unwrap();
    for (field, value) in [
        ("subnet", json!("192.0.2.0/25")),
        ("gateway", json!("192.0.2.254")),
        ("policy", json!({"mode":"unrestricted"})),
    ] {
        let mut changed = target_network.clone();
        changed[field] = value;
        firemage_queries::update_network(&db, target_row.clone(), changed.to_string())
            .await
            .unwrap();
        let error = runtime
            .ensure_snapshot_network(&target_owner, &saved, &target)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("differs from the snapshot"),
            "{field}: {error}"
        );
    }
    saved.network.as_mut().unwrap().policy = firemage_wire::NetworkPolicy::HostOnly {
        address6: None,
        address: Some("198.51.100.10".parse().unwrap()),
    };
    target_network["policy"] = json!({"mode":"host-only","address":"198.51.100.11"});
    firemage_queries::update_network(&db, target_row, target_network.to_string())
        .await
        .unwrap();
    assert!(
        runtime
            .ensure_snapshot_network(&target_owner, &saved, &target)
            .await
            .is_err()
    );

    target.network.as_mut().unwrap().address = Some("192.0.2.3".parse().unwrap());
    assert!(compatibility::ensure_target(&saved, &target).is_err());
    target.network.as_mut().unwrap().address = Some("192.0.2.2".parse().unwrap());
    target.network.as_mut().unwrap().mac = Some("02:aa:00:00:00:03".into());
    assert!(compatibility::ensure_target(&saved, &target).is_err());
    target.network = None;
    assert!(compatibility::ensure_target(&saved, &target).is_err());
}

#[test]
fn snapshots_accept_only_the_assigned_web_terminal_device() {
    let mut manifest = manifest();
    manifest.spec.web_terminal = Some(Default::default());
    let mut actual = config(&manifest.spec);
    actual["vsock"] = json!({"guest_cid":3,"uds_path":"/shell/vsock.sock"});
    compatibility::ensure_config(&actual, &manifest.spec).unwrap();
    actual["vsock"]["uds_path"] = json!("/another.sock");
    assert!(compatibility::ensure_config(&actual, &manifest.spec).is_err());
    let mut target = manifest.spec.clone();
    compatibility::ensure_target(&manifest, &target).unwrap();
    target.web_terminal = None;
    assert!(compatibility::ensure_target(&manifest, &target).is_err());
}

// S3: a library restore refuses changed session limits but not a changed command.
#[test]
fn library_restore_refuses_changed_web_terminal_limits() {
    let mut manifest = manifest();
    manifest.spec.web_terminal = Some(Default::default());
    let mut target = manifest.spec.clone();
    target.web_terminal.as_mut().unwrap().command = vec!["/bin/bash".into()];
    compatibility::ensure_target(&manifest, &target).unwrap();
    for change in [
        |t: &mut firemage_wire::WebTerminal| t.max_sessions = 3,
        |t: &mut firemage_wire::WebTerminal| t.scrollback_kib = 64,
        |t: &mut firemage_wire::WebTerminal| t.detached_timeout_secs = 60,
    ] {
        let mut target = manifest.spec.clone();
        change(target.web_terminal.as_mut().unwrap());
        let error = compatibility::ensure_target(&manifest, &target).unwrap_err();
        assert!(
            error.to_string().contains("web_terminal settings changed"),
            "{error}"
        );
    }
}

// A restored guest keeps the main PTY it booted with; old manifests parse as tty off.
#[test]
fn library_restore_refuses_a_changed_workload_tty() {
    let mut manifest = manifest();
    let tty = json!({"name":"source","rootfs":{"kind":"oci","image":"example/agent:1"},
        "web_terminal":{},"workload":{"tty":true}});
    manifest.spec = serde_json::from_value(tty).unwrap();
    compatibility::ensure_target(&manifest, &manifest.spec.clone()).unwrap();
    for change in [
        |w: &mut firemage_wire::Workload| w.tty_serial = false,
        |w: &mut firemage_wire::Workload| w.tty = false,
    ] {
        let mut target = manifest.spec.clone();
        change(target.workload.as_mut().unwrap());
        let error = compatibility::ensure_target(&manifest, &target).unwrap_err();
        assert!(error.to_string().contains("workload.tty"), "{error}");
    }
}

#[test]
fn restore_refuses_snapshots_from_another_firecracker_release() {
    let manifest = manifest();
    compatibility::ensure_firecracker(&manifest, &json!({"firecracker_version":"1.16.1"})).unwrap();
    let error =
        compatibility::ensure_firecracker(&manifest, &json!({"firecracker_version":"1.17.0"}))
            .unwrap_err()
            .to_string();
    assert!(
        error.contains("saved by Firecracker 1.16.1") && error.contains("runs 1.17.0"),
        "{error}"
    );
    assert!(compatibility::ensure_firecracker(&manifest, &json!({})).is_err());
}

#[test]
fn restore_accepts_patch_releases_of_the_saving_minor() {
    let mut manifest = manifest();
    let host = |version: &str| json!({ "firecracker_version": version });
    for version in ["1.16.0", "1.16.7", "v1.16.2", "1.16.2-dev"] {
        compatibility::ensure_firecracker(&manifest, &host(version)).unwrap();
    }
    for version in ["1.15.1", "2.16.1", "1.16", "1.x.1"] {
        assert!(compatibility::ensure_firecracker(&manifest, &host(version)).is_err());
    }
    // An unparsable release restores only on exactly the same release.
    manifest.firecracker_version = "custom".into();
    compatibility::ensure_firecracker(&manifest, &host("custom")).unwrap();
    assert!(compatibility::ensure_firecracker(&manifest, &host("1.16.1")).is_err());
}

#[test]
fn snapshot_reclaim_setting_and_device_must_match_target() {
    let mut saved = manifest();
    let target = saved.spec.clone();
    saved.spec.memory_management.reclaim = true;
    assert!(compatibility::ensure_target(&saved, &target).is_err());
    let target = saved.spec.clone();
    compatibility::ensure_target(&saved, &target).unwrap();
    let mut actual = config(&target);
    assert!(compatibility::ensure_config(&actual, &target).is_err());
    actual["balloon"] = crate::memory_reclaim::configuration();
    compatibility::ensure_config(&actual, &target).unwrap();
    saved.spec.memory_management.reclaim = false;
    assert!(compatibility::ensure_target(&saved, &target).is_err());
}
