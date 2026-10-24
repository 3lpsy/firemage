use super::{mirror::disk_bytes, stamp::base_stamp};
use crate::Runtime;
use firemage_wire::{RunState, VmSpec};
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
    let runtime = runtime(
        dir.path(),
        firemage_queries::DatabaseConnection::Disconnected,
    );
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
