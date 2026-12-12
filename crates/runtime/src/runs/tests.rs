use super::{mirror::disk_bytes, stamp::base_stamp};
use crate::Runtime;
use firemage_runtime_netmon::CaptureReason;
use firemage_wire::{NetworkEventFilter, RunState, VmSpec};
use serde_json::json;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
};

fn job(extra: serde_json::Value) -> VmSpec {
    let mut spec = json!({
        "name":"job","kind":"job","security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:stable","size_mib":128},
        "workload":{"command":["/bin/sh","-c","exit 3"]},
        "drives":[{"id":"data","asset":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/data:1"}}]
    });
    for (key, value) in extra.as_object().unwrap() {
        spec[key] = value.clone();
    }
    serde_json::from_value(spec).unwrap()
}

fn runtime(dir: &std::path::Path, db: firemage_queries::DatabaseConnection) -> Runtime {
    runtime_at(dir, db, firemage_wire::ExtractionIsolation::Full)
}

fn runtime_at(
    dir: &std::path::Path,
    db: firemage_queries::DatabaseConnection,
    isolation: firemage_wire::ExtractionIsolation,
) -> Runtime {
    Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.into()),
            allow_trusted_vms: Some(true),
            extraction_isolation: Some(isolation),
            ..Default::default()
        },
    )
}

#[test]
fn clone_disk_copies_only_allocated_extents_and_isolates_writes() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("rootfs.ext4");
    let mut file = std::fs::File::create(&base).unwrap();
    file.set_len(64 * 1024 * 1024).unwrap();
    file.write_all(b"head").unwrap();
    file.seek(SeekFrom::Start(32 * 1024 * 1024)).unwrap();
    file.write_all(b"middle").unwrap();
    file.sync_all().unwrap();
    drop(file);
    let clone = dir.path().join("disk.ext4");
    super::clone_disk(&base, &clone).unwrap();
    let (base_meta, clone_meta) = (base.metadata().unwrap(), clone.metadata().unwrap());
    assert_eq!(clone_meta.len(), base_meta.len());
    assert!(
        clone_meta.blocks() <= base_meta.blocks(),
        "clone lost sparseness"
    );
    assert_eq!(clone_meta.mode() & 0o777, 0o600);
    let read_at = |path: &std::path::Path, offset: u64, len: usize| {
        let mut file = std::fs::File::open(path).unwrap();
        file.seek(SeekFrom::Start(offset)).unwrap();
        let mut buffer = vec![0; len];
        file.read_exact(&mut buffer).unwrap();
        buffer
    };
    assert_eq!(read_at(&clone, 0, 4), b"head");
    assert_eq!(read_at(&clone, 32 * 1024 * 1024, 6), b"middle");
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&clone)
        .unwrap();
    writer.write_all(b"RUN!").unwrap();
    drop(writer);
    assert_eq!(read_at(&base, 0, 4), b"head");
    assert!(
        super::clone_disk(&base, &clone).is_err(),
        "clone must not overwrite"
    );
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&base, &link).unwrap();
    assert!(super::clone_disk(&link, &dir.path().join("other")).is_err());
}

#[test]
fn stamp_follows_base_inputs_only() {
    let stamp = base_stamp(&job(json!({}))).unwrap();
    for same in [
        json!({"userdata":"echo hi"}),
        json!({"environment":{"A":"b"}}),
        json!({"attachments":[{"asset_id":"10000000-0000-4000-8000-000000000001","destination":"/x"}]}),
        json!({"vcpus":4,"memory_mib":2048}),
        json!({"kind":"persistent"}),
    ] {
        assert_eq!(base_stamp(&job(same.clone())).unwrap(), stamp, "{same}");
    }
    for changed in [
        json!({"workload":{"command":["/bin/sh","-c","exit 4"]}}),
        json!({"rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:next","size_mib":128}}),
        json!({"drives":[]}),
        json!({"drives":[{"id":"data","asset":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/data:1"},"read_only":true}]}),
    ] {
        assert_ne!(
            base_stamp(&job(changed.clone())).unwrap(),
            stamp,
            "{changed}"
        );
    }
}

#[tokio::test]
async fn fresh_base_adopts_unstamped_disks_and_regenerates_on_change() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(dir.path(), firemage_queries::DatabaseConnection::default());
    let vm = runtime.directory("vm");
    std::fs::create_dir_all(&vm).unwrap();
    let write_base = || {
        std::fs::write(vm.join("rootfs.ext4"), b"base").unwrap();
        std::fs::write(vm.join("drive-data.img"), b"data").unwrap();
    };
    // A command override on a disk without the newer init cannot run: regenerate.
    write_base();
    runtime
        .ensure_fresh_base("vm", &job(json!({})))
        .await
        .unwrap();
    assert!(!vm.join("rootfs.ext4").exists() && !vm.join("drive-data.img").exists());
    assert!(vm.join("base-stamp").is_file());
    std::fs::remove_file(vm.join("base-stamp")).unwrap();
    // Without an override the existing disk is adopted as the base.
    let plain = job(json!({"workload":null}));
    write_base();
    runtime.ensure_fresh_base("vm", &plain).await.unwrap();
    assert_eq!(std::fs::read(vm.join("rootfs.ext4")).unwrap(), b"base");
    assert_eq!(
        std::fs::read_to_string(vm.join("base-stamp")).unwrap(),
        base_stamp(&plain).unwrap()
    );
    runtime.ensure_fresh_base("vm", &plain).await.unwrap();
    assert!(
        vm.join("rootfs.ext4").exists(),
        "matching stamp keeps the base"
    );
    std::fs::write(vm.join("oci-init-version"), b"1\n").unwrap();
    runtime
        .ensure_fresh_base("vm", &job(json!({})))
        .await
        .unwrap();
    assert!(!vm.join("rootfs.ext4").exists() && !vm.join("oci-init-version").exists());
    assert!(!vm.join("drive-data.img").exists());
    assert_eq!(
        std::fs::read_to_string(vm.join("base-stamp")).unwrap(),
        base_stamp(&job(json!({}))).unwrap()
    );
}

/// Needs e2fsprogs; skipped where `mkfs.ext4` or `debugfs` are unavailable.
#[tokio::test]
async fn finalize_reads_the_exit_code_with_host_debugfs_at_isolation_none() {
    let tools_present = ["mkfs.ext4", "debugfs"]
        .iter()
        .all(|tool| std::process::Command::new(tool).arg("-V").output().is_ok());
    if !tools_present {
        eprintln!("skipping: e2fsprogs unavailable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = runtime_at(
        dir.path(),
        db.clone(),
        firemage_wire::ExtractionIsolation::None,
    );
    let vm = runtime.define(&user.id, job(json!({}))).await.unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let run = firemage_queries::insert_run(&db, &user.id, &vm.id, None)
        .await
        .unwrap();
    let run_dir = runtime.run_directory(&vm.id, &run.id);
    let guest = dir.path().join("guest");
    std::fs::create_dir_all(guest.join("firemage/output")).unwrap();
    std::fs::write(guest.join("firemage/output/exit-code"), b"7\n").unwrap();
    std::fs::create_dir_all(&run_dir).unwrap();
    firemage_assets::ext4(&guest, &run_dir.join("disk.ext4"), 16, "run")
        .await
        .unwrap();
    std::fs::write(run_dir.join("drive-data.img"), vec![0; 4096]).unwrap();
    let finished = runtime
        .finalize_run(&row, run, RunState::Stopped, None)
        .await
        .unwrap();
    assert_eq!(finished.exit_code, Some(7));
    assert_eq!(finished.disk_bytes as u64, 16 * 1024 * 1024 + 4096);
    assert_eq!(disk_bytes(&run_dir), 16 * 1024 * 1024 + 4096);
    assert!(finished.finished_at.is_some());
    assert!(!run_dir.join("exit-code").exists());
}

#[tokio::test]
async fn finalize_records_why_an_exit_code_could_not_be_read() {
    if std::process::Command::new("debugfs")
        .arg("-V")
        .output()
        .is_err()
    {
        eprintln!("skipping: e2fsprogs unavailable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = runtime_at(
        dir.path(),
        db.clone(),
        firemage_wire::ExtractionIsolation::None,
    );
    let vm = runtime.define(&user.id, job(json!({}))).await.unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let run = firemage_queries::insert_run(&db, &user.id, &vm.id, None)
        .await
        .unwrap();
    let run_dir = runtime.run_directory(&vm.id, &run.id);
    std::fs::create_dir_all(&run_dir).unwrap();
    // Not an ext4 image at all: the parser fails, and the run says so.
    std::fs::write(run_dir.join("disk.ext4"), vec![0; 1 << 20]).unwrap();
    let finished = runtime
        .finalize_run(&row, run, RunState::Stopped, None)
        .await
        .unwrap();
    assert_eq!(finished.exit_code, None);
    let error = finished.error.unwrap_or_default();
    assert!(error.starts_with("exit code unreadable: "), "{error}");
}

#[tokio::test]
async fn history_measures_existing_disks_and_scopes_measurements_to_the_owner() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "disk-owner".into(), None, true, None)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&db, "other-owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = runtime(directory.path(), db.clone());
    let vm = runtime.define(&owner.id, job(json!({}))).await.unwrap();
    let run = firemage_queries::insert_run(&db, &owner.id, &vm.id, None)
        .await
        .unwrap();
    let path = runtime.run_directory(&vm.id, &run.id);
    std::fs::create_dir_all(&path).unwrap();
    let mut file = std::fs::File::create(path.join("disk.ext4")).unwrap();
    file.set_len(8 * 1024 * 1024 * 1024).unwrap();
    file.write_all(&[1; 4096]).unwrap();
    file.sync_all().unwrap();
    let history = runtime.runs(&owner.id, &vm.id).await.unwrap();
    let usage = history.runs[0].disk_usage.as_ref().unwrap();
    assert_eq!(usage.capacity_bytes, 8 * 1024 * 1024 * 1024);
    assert_eq!(
        usage.allocated_bytes,
        file.metadata().unwrap().blocks() * 512
    );
    assert!(runtime.runs(&other.id, &vm.id).await.is_err());
    assert!(runtime.run(&other.id, &vm.id, &run.id).await.is_err());
    file.set_len(0).unwrap();
    file.sync_all().unwrap();
    let refreshed = runtime
        .run(&owner.id, &vm.id, &run.id)
        .await
        .unwrap()
        .disk_usage
        .unwrap();
    assert_eq!(refreshed.capacity_bytes, 0);
    assert_eq!(refreshed.allocated_bytes, 0);
}

/// An owner with an isolated network for the monitored Job below.
async fn network_owner(db: &firemage_queries::DatabaseConnection) -> String {
    let owner = firemage_queries::add_user(db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    firemage_queries::insert_network(
        db,
        &owner,
        "net",
        json!({"name":"net","subnet":"172.30.0.0/24","gateway":"172.30.0.1","policy":{"mode":"isolated"}}).to_string(),
    )
    .await
    .unwrap();
    owner
}
fn monitored_job() -> VmSpec {
    serde_json::from_value(json!({
        "name":"mon","kind":"job","security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example/runner:stable"},
        "network":{"network":"net","address":"172.30.0.2","mac":"02:00:00:00:00:02"},
        "monitoring":{"network":true,"level":"metadata"}
    }))
    .unwrap()
}
fn network_flow(at: i64) -> firemage_wire::NetworkEvent {
    firemage_wire::NetworkEvent {
        id: 0,
        at,
        run: None,
        kind: firemage_wire::NetworkEventKind::Flow,
        proto: None,
        src: None,
        src_port: None,
        dst: None,
        dst_port: None,
        host: Some("api.example.com".into()),
        method: None,
        path: None,
        status: None,
        rule: None,
        verdict: firemage_wire::Verdict::Allowed,
        reason: None,
        bytes_in: 10,
        bytes_out: 0,
        duration_ms: None,
        headers: None,
        detail: Some(json!({"packets": 2})),
    }
}

#[tokio::test]
async fn job_runs_scope_rows_finalize_totals_refuse_live_clear_and_cascade() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = network_owner(&db).await;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            allow_trusted_vms: Some(true),
            network_max_rows: Some(1000),
            ..Default::default()
        },
    );
    let vm = runtime.define(&owner, monitored_job()).await.unwrap();
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let run = firemage_queries::insert_run(&runtime.db, &owner, &vm.id, None)
        .await
        .unwrap();
    std::fs::create_dir_all(runtime.run_directory(&vm.id, &run.id)).unwrap();
    std::fs::write(
        runtime.netmon().pcap_path(&vm.id, Some(&run.id)),
        vec![0u8; 64],
    )
    .unwrap();
    let (capture, tx) = runtime
        .netmon()
        .register_detached(&owner, &vm.id, Some(&run.id), CaptureReason::Boot, false)
        .await
        .unwrap();
    tx.send(network_flow(1)).await.unwrap();
    tx.send(network_flow(2)).await.unwrap();
    let error = runtime
        .netmon()
        .clear_network(&owner, &vm.id, None)
        .await
        .unwrap_err();
    assert!(error.is::<firemage_runtime_netmon::CaptureActive>());
    let error = runtime
        .netmon()
        .clear_network(&owner, &vm.id, Some(&run.id))
        .await
        .unwrap_err();
    assert!(error.is::<firemage_runtime_netmon::CaptureActive>());
    let summary = runtime
        .netmon()
        .network_summary(&owner, &vm.id, None)
        .await
        .unwrap();
    assert!(summary.active, "the latest run is the live capture");
    assert_eq!(summary.pcap_bytes, 64);
    runtime.netmon().stop_capture(&vm.id).await;
    assert!(runtime.netmon().capture(&vm.id).is_none() && capture.is_drained());
    let finished = runtime
        .finalize_run(&row, run.clone(), firemage_wire::RunState::Stopped, None)
        .await
        .unwrap();
    assert_eq!((finished.network_rows, finished.network_bytes), (2, 64));
    let run_view = firemage_queries::run_view(finished);
    assert_eq!(run_view.network_rows, 2);
    let events = runtime
        .netmon()
        .network_events(&owner, &vm.id, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert_eq!(
        events.total, 2,
        "a Job read without a run reads the latest run"
    );
    assert_eq!(events.events[0].run.as_deref(), Some(run.id.as_str()));
    assert!(
        runtime
            .netmon()
            .network_events(
                "0e6f4b2a-3c1d-4e5f-8a9b-0c1d2e3f4a5b",
                &vm.id,
                &NetworkEventFilter::default()
            )
            .await
            .is_err(),
        "foreign owner cannot read"
    );
    let cleared = runtime
        .netmon()
        .clear_network(&owner, &vm.id, Some(&run.id))
        .await
        .unwrap();
    assert_eq!((cleared.deleted, cleared.pcap_removed), (2, true));
    assert!(!runtime.netmon().pcap_path(&vm.id, Some(&run.id)).exists());
    // VM delete cascades the remaining rows of every run.
    let (_, tx) = runtime
        .netmon()
        .register_detached(&owner, &vm.id, Some(&run.id), CaptureReason::Boot, false)
        .await
        .unwrap();
    tx.send(network_flow(3)).await.unwrap();
    runtime.netmon().stop_capture(&vm.id).await;
    runtime
        .delete_runs(&owner, &vm.id, std::slice::from_ref(&run.id))
        .await
        .unwrap();
    assert_eq!(
        firemage_queries::count_events_in_scope(&runtime.db, &owner, &vm.id, None)
            .await
            .unwrap(),
        0
    );
}
