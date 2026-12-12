use crate::Runtime;
use firemage_wire::VmSpec;

mod run_admission;

mod source_revision;

#[tokio::test]
async fn snapshot_marker_is_bound_to_mount_attachments() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({"name":"mounted","mounts":[{"mount_id":"12345678-1234-1234-1234-123456789012","guest_path":"/workspace"}]})).unwrap();
    assert!(runtime.ensure_mounts_frozen("vm", &spec).is_err());
    assert!(!runtime.is_mount_restore_pending("vm", &spec).unwrap());
    runtime.record_mounts_frozen("vm", &spec).unwrap();
    runtime.ensure_mounts_frozen("vm", &spec).unwrap();
    assert!(runtime.is_mount_restore_pending("vm", &spec).unwrap());
    spec.mounts[0].startup = firemage_mount_types::MountStartup::Blocking;
    runtime.ensure_mounts_frozen("vm", &spec).unwrap();
    assert!(runtime.is_mount_restore_pending("vm", &spec).unwrap());
    spec.mounts[0].guest_path = "/different".into();
    assert!(runtime.ensure_mounts_frozen("vm", &spec).is_err());
    assert!(runtime.is_mount_restore_pending("vm", &spec).is_err());
    spec.mounts[0].guest_path = "/workspace".into();
    runtime.clear_mounts_frozen("vm").unwrap();
    assert!(runtime.ensure_mounts_frozen("vm", &spec).is_err());
    assert!(!runtime.is_mount_restore_pending("vm", &spec).unwrap());
}

#[tokio::test]
async fn frozen_mounts_retry_even_when_all_streams_are_tracked() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(serde_json::json!({"name":"vm"})).unwrap(),
        )
        .await
        .unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner.id, &vm.id)
        .await
        .unwrap();
    let spec: VmSpec = serde_json::from_value(serde_json::json!({"name":"vm","mounts":[{
        "mount_id":"12345678-1234-1234-1234-123456789012","guest_path":"/workspace"
    }]}))
    .unwrap();
    runtime
        .mount_streams
        .lock()
        .await
        .insert(vm.id.clone(), vec![spec.mounts[0].mount_id.clone()]);
    let error = runtime.recover_vm_mounts(&row, &spec).await.unwrap_err();
    assert!(
        error.to_string().contains("legacy mounted guests"),
        "{error:#}"
    );
    runtime.record_mounts_frozen(&vm.id, &spec).unwrap();
    let error = runtime.recover_vm_mounts(&row, &spec).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("compatible managed mount control is required"),
        "{error:#}"
    );
    assert!(runtime.is_mount_restore_pending(&vm.id, &spec).unwrap());
}

#[tokio::test]
async fn mounts_require_new_managed_init_or_explicit_byo_contract() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let mut spec: VmSpec = serde_json::from_value(serde_json::json!({"name":"mounted","mounts":[{"mount_id":"12345678-1234-1234-1234-123456789012","guest_path":"/workspace"}]})).unwrap();
    assert!(runtime.ensure_mount_init("vm", &spec).is_err());
    spec.mount_init = Some(firemage_wire::MountInit::ManagedV1);
    runtime.ensure_mount_init("vm", &spec).unwrap();
    spec.rootfs = Some(firemage_wire::Asset::Oci {
        connection: Some(firemage_wire::OutboundConnection::direct()),
        image: "example/image:latest".into(),
        size_mib: 64,
        registry: None,
    });
    std::fs::create_dir_all(runtime.directory("vm")).unwrap();
    std::fs::write(runtime.directory("vm").join("rootfs.ext4"), "disk").unwrap();
    std::fs::write(runtime.directory("vm").join("oci-init-version"), "1\n").unwrap();
    assert!(runtime.ensure_mount_init("vm", &spec).is_err());
    for version in ["3\n", "4\n", "5\n", "6\n"] {
        std::fs::write(runtime.directory("vm").join("oci-init-version"), version).unwrap();
        runtime.ensure_mount_init("vm", &spec).unwrap();
    }
}

#[test]
fn storage_broker_stop_drains_admitted_operation() {
    use std::io::Read;
    let (mut peer, socket) = std::os::unix::net::UnixStream::pair().unwrap();
    let stop_socket = socket.try_clone().unwrap();
    let (admitted, admission) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let _socket = socket;
        admitted.send(()).unwrap();
        released.recv().unwrap();
    });
    admission.recv().unwrap();
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let broker = super::StorageBroker {
        cancelled: cancelled.clone(),
        socket: stop_socket,
        thread,
    };
    let (finished, completion) = std::sync::mpsc::channel();
    let stop = std::thread::spawn(move || {
        broker.stop().unwrap();
        finished.send(()).unwrap();
    });
    peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
    assert!(matches!(
        completion.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    release.send(()).unwrap();
    completion.recv().unwrap();
    stop.join().unwrap();
}

#[tokio::test]
async fn deleting_private_state_preserves_sources_and_rejects_symlink_roots() {
    let directory = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let id = uuid::Uuid::new_v4().to_string();
    let state = directory.path().join("mount-state").join(&id);
    let source = directory.path().join("source");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("keep"), "source").unwrap();
    std::os::unix::fs::symlink(&source, state.join("link")).unwrap();
    runtime.delete_mount_private_state(&id).await.unwrap();
    assert!(!state.exists());
    assert_eq!(std::fs::read(source.join("keep")).unwrap(), b"source");
    std::os::unix::fs::symlink(&source, &state).unwrap();
    assert!(runtime.delete_mount_private_state(&id).await.is_err());
    assert_eq!(std::fs::read(source.join("keep")).unwrap(), b"source");
}

#[tokio::test]
async fn lifecycle_futures_do_not_embed_cloud_setup() {
    fn future_size<F: std::future::Future>(_: impl FnOnce() -> F) -> usize {
        std::mem::size_of::<F>()
    }
    let runtime = Runtime::new(
        firemage_queries::connect("sqlite::memory:").await.unwrap(),
        Default::default(),
    );
    let definition: firemage_wire::MountDefinition = serde_json::from_value(serde_json::json!({
        "name":"source", "source":{"kind":"remote", "endpoint_id":"directory"}
    }))
    .unwrap();
    let source = future_size(|| runtime.mount_source_stream("owner", "mount", &definition, None));
    let action = future_size(|| runtime.action("owner", "vm", firemage_wire::VmAction::Prepare));
    eprintln!("mount source future: {source} bytes; VM action future: {action} bytes");
    assert!(
        source < 4096,
        "cloud setup leaked into caller future: {source}"
    );
    assert!(action < 4096, "VM lifecycle future is too large: {action}");
}

#[test]
fn failed_reattachment_backs_off_until_cleared() {
    let retries = super::Retries::default();
    retries.ensure_due("vm").unwrap();
    let cause = anyhow::anyhow!("mount worker exited (exit status: 1)").context("mount m1");
    retries.record_failure("vm", &cause);
    // CORE-066: the stored error keeps the cause instead of a bare retry notice.
    let refused = retries.ensure_due("vm").unwrap_err().to_string();
    assert!(
        refused.starts_with("mount synchronization failed: mount m1: mount worker exited (exit status: 1); next retry in "),
        "{refused}"
    );
    retries.ensure_due("other").unwrap();
    retries.clear("vm");
    retries.ensure_due("vm").unwrap();
}

fn run_managed_workload(
    kind: firemage_wire::VmKind,
    userdata: &str,
) -> (tempfile::TempDir, std::process::Output) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let input = root.join("input");
    let bin = root.join("bin");
    std::fs::create_dir_all(input.join("firemage")).unwrap();
    std::fs::create_dir(&bin).unwrap();
    for (path, event) in [
        (bin.join("sync"), "sync"),
        (bin.join("reboot"), "reboot"),
        (input.join("firemage/firemage-guest"), "flush"),
    ] {
        let stub = format!("#!/bin/sh\nprintf '{event}\\n' >> \"$EVENTS\"\n");
        firemage_test_support::write_executable(&path, &stub, 0o700);
    }
    std::fs::write(input.join("user-data"), userdata).unwrap();
    std::fs::write(
        input.join("firemage/workload.sh"),
        crate::workload::script(kind, None, false),
    )
    .unwrap();
    let script = super::workload_script()
        .replace("/firemage/input", &input.to_string_lossy())
        .replace("/firemage/output", &root.join("output").to_string_lossy())
        .replace(
            "while :; do sleep 3600 & wait \"$!\"; done",
            "exit \"$status\"",
        );
    let path = root.join("workload.sh");
    std::fs::write(&path, script).unwrap();
    let output = std::process::Command::new("/bin/sh")
        .arg(path)
        .arg(root)
        .args([
            "/bin/sh",
            "-c",
            "printf 'workload\\n' >> \"$EVENTS\"; exit 7",
        ])
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("EVENTS", root.join("events"))
        .output()
        .unwrap();
    (directory, output)
}

#[test]
fn managed_workloads_preserve_completion_and_final_sync_diagnostics() {
    use firemage_wire::VmKind;
    for kind in [VmKind::Persistent, VmKind::Job] {
        let (directory, output) =
            run_managed_workload(kind, "printf 'userdata\\n' >> \"$EVENTS\"\n");
        assert_eq!(output.status.code(), Some(7), "{output:?}");
        assert_eq!(
            std::fs::read_to_string(directory.path().join("output/exit-code")).unwrap(),
            "7\n"
        );
        let serial = String::from_utf8(output.stdout).unwrap();
        assert!(serial.contains("[firemage] userdata started\n[firemage] userdata completed\n[firemage] main program started\n"), "{serial}");
        assert!(
            serial.contains("[firemage] workload exited with status 7\n"),
            "{serial}"
        );
        let events = std::fs::read_to_string(directory.path().join("events")).unwrap();
        if kind == VmKind::Persistent {
            assert!(
                serial
                    .contains("[firemage] main program will not restart; guest remains running\n"),
                "{serial}"
            );
            assert_eq!(events, "userdata\nworkload\nsync\n");
        } else {
            assert_eq!(events, "userdata\nworkload\nsync\n");
        }
    }
}

#[test]
fn managed_userdata_failure_reports_its_stage_and_skips_workload() {
    let (directory, output) = run_managed_workload(firemage_wire::VmKind::Job, "exit 17\n");
    assert_eq!(output.status.code(), Some(17), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(directory.path().join("output/exit-code")).unwrap(),
        "17\n"
    );
    let serial = String::from_utf8(output.stdout).unwrap();
    assert!(
        serial.contains("[firemage] userdata exited with status 17\n"),
        "{serial}"
    );
    assert!(!serial.contains("main program started"), "{serial}");
    assert_eq!(
        std::fs::read_to_string(directory.path().join("events")).unwrap(),
        "sync\n"
    );
}

#[test]
fn guest_ignore_patterns_the_mount_dropped_are_reported() {
    use super::binding::dropped_ignores;
    let list = |patterns: &[&str]| patterns.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    let current = list(&["target/", "tmp"]);
    // Equal, smaller and empty guest lists hide nothing the worker shows.
    for guest in [list(&["tmp", "target"]), list(&["tmp/"]), list(&[])] {
        assert!(dropped_ignores(&guest, &current).is_empty(), "{guest:?}");
    }
    assert_eq!(
        dropped_ignores(&list(&["tmp", "cache/", "node_modules"]), &current),
        ["cache", "node_modules"]
    );
}

#[test]
fn guest_ordered_ignore_rules_must_match_before_reusing_a_binding() {
    use super::binding::ensure_ordered_ignores_current;
    let filter = |patterns: &[&str]| firemage_mount_types::MountFilter {
        ignore: patterns.iter().map(|p| p.to_string()).collect(),
        ..Default::default()
    };
    let ordered = filter(&["ios/build", "!ios/build/device-testing.zip"]);
    assert!(ensure_ordered_ignores_current(&ordered, &ordered).is_ok());
    for old in [
        filter(&["ios/build"]),
        filter(&["!ios/build/device-testing.zip", "ios/build"]),
        filter(&["ios/build/", "!ios/build/device-testing.zip"]),
    ] {
        assert!(ensure_ordered_ignores_current(&old, &ordered).is_err());
        assert!(ensure_ordered_ignores_current(&ordered, &old).is_err());
    }
    assert!(ensure_ordered_ignores_current(&filter(&[]), &filter(&[r"\!literal"])).is_err());
    assert!(ensure_ordered_ignores_current(&filter(&[]), &filter(&["target"])).is_ok());
}

#[tokio::test]
async fn mount_phases_reach_the_vm_log_under_mount() {
    const VM: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    super::logged::logged(VM, "pause", async { anyhow::Ok(()) })
        .await
        .unwrap();
    let failed = super::logged::logged(VM, "live apply", async {
        anyhow::Result::<()>::Err(anyhow::anyhow!("guest did not answer"))
    })
    .await;
    assert!(failed.is_err());
    let records = recorded.records();
    let summary: Vec<_> = records
        .iter()
        .map(|(_, record)| (record.source, record.level, record.message.as_str()))
        .collect();
    use firemage_vm_log_layer::VmLogSource::Mount;
    use firemage_wire_vm_log::VmLogLevel::{Debug, Error, Info};
    assert_eq!(
        summary,
        [
            (Mount, Debug, "mount phase started"),
            (Mount, Info, "mount phase finished"),
            (Mount, Debug, "mount phase started"),
            (Mount, Error, "mount phase failed"),
        ]
    );
    assert_eq!(records[3].1.fields["phase"], "live apply");
}
