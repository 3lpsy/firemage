use super::next::{NEXT_DISK, NEXT_RECORD, NextRecord};
use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;

async fn fixture() -> (tempfile::TempDir, Runtime, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    (dir, runtime, user.id)
}
fn spec(rootfs: serde_json::Value, kind: &str) -> VmSpec {
    serde_json::from_value(json!({
        "name":"rebuilt","kind":kind,"security":{"mode":"trusted"},"web_terminal":{},
        "rootfs":rootfs,"volumes":[{"name":"cache","size_mib":64,"guest_path":"/cache"}]
    }))
    .unwrap()
}
fn remote() -> serde_json::Value {
    json!({"kind":"remote","connection":{"route":{"mode":"direct"},"dns":"server"},"url":"https://example.com/root.img","sha256":"0000000000000000000000000000000000000000000000000000000000000000"})
}
fn oci(tag: &str) -> serde_json::Value {
    json!({"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":format!("example.com/app:{tag}"),"size_mib":512})
}
async fn insert(runtime: &Runtime, owner: &str, spec: &VmSpec) -> firemage_orm::vms::Model {
    let row = firemage_queries::insert_vm(
        &runtime.db,
        owner,
        &spec.name,
        serde_json::to_string(spec).unwrap(),
        format!("/tmp/{}.sock", spec.name),
    )
    .await
    .unwrap();
    let directory = runtime.directory(&row.id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("rootfs.ext4"), b"old").unwrap();
    std::fs::write(directory.join("volume-cache.ext4"), b"kept").unwrap();
    row
}
fn stage_next(runtime: &Runtime, id: &str, spec: &VmSpec, content: &[u8]) {
    let directory = runtime.directory(id);
    std::fs::write(directory.join(NEXT_DISK), content).unwrap();
    let record = serde_json::to_vec(&NextRecord::of(spec).unwrap()).unwrap();
    std::fs::write(directory.join(NEXT_RECORD), record).unwrap();
}

#[tokio::test]
async fn disk_replacement_invalidates_raw_snapshot_provenance() {
    let (dir, runtime, owner) = fixture().await;
    let mut definition = spec(oci("1"), "persistent");
    definition.security.mode = firemage_wire::IsolationMode::Jailed;
    definition.web_terminal = None;
    let row = insert(&runtime, &owner, &definition).await;
    let state = dir.path().join("state");
    let memory = dir.path().join("memory");
    std::fs::write(&state, b"state").unwrap();
    std::fs::write(&memory, b"memory").unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();

    stage_next(&runtime, &row.id, &definition, b"replacement root");
    runtime.settle_rebuild(&row, &definition).await.unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();

    runtime
        .delete_volume(&owner, &row.id, "cache")
        .await
        .unwrap();
    std::fs::write(
        runtime.directory(&row.id).join("volume-cache.ext4"),
        b"new volume",
    )
    .unwrap();
    assert!(runtime.ensure_snapshot(&row, state, memory).await.is_err());
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
}

#[tokio::test]
async fn a_saved_rebuild_swaps_the_root_disk_and_keeps_volumes() {
    let (_dir, runtime, owner) = fixture().await;
    let row = insert(&runtime, &owner, &spec(remote(), "persistent")).await;
    let directory = runtime.directory(&row.id);
    let candidate = spec(oci("2"), "persistent");
    let error = runtime
        .update(&owner, &row.id, candidate.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("firemage vm rebuild"), "{error}");

    // A matching rebuilt disk lets the edit through, including the OCI init checks.
    stage_next(&runtime, &row.id, &candidate, b"new");
    std::fs::write(directory.join("rootfs.partial"), b"torn").unwrap();
    runtime
        .update(&owner, &row.id, candidate.clone())
        .await
        .unwrap();
    runtime.settle_rebuild(&row, &candidate).await.unwrap();
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"new"
    );
    assert_eq!(
        std::fs::read(directory.join("volume-cache.ext4")).unwrap(),
        b"kept"
    );
    assert_eq!(
        std::fs::read(directory.join("oci-init-version")).unwrap(),
        b"6\n"
    );
    for leftover in [NEXT_DISK, NEXT_RECORD, "rootfs.partial"] {
        assert!(!directory.join(leftover).exists(), "{leftover}");
    }

    // A leftover for another rootfs is discarded; a non-OCI swap drops the init version.
    stage_next(&runtime, &row.id, &spec(oci("3"), "persistent"), b"other");
    runtime.settle_rebuild(&row, &candidate).await.unwrap();
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"new"
    );
    assert!(!directory.join(NEXT_DISK).exists());
    let plain = spec(remote(), "persistent");
    stage_next(&runtime, &row.id, &plain, b"plain");
    runtime.settle_rebuild(&row, &plain).await.unwrap();
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"plain"
    );
    assert!(!directory.join("oci-init-version").exists());
}

#[tokio::test]
async fn the_save_refuses_a_vm_edited_or_started_during_the_pull() {
    let (_dir, runtime, owner) = fixture().await;
    let stored = spec(remote(), "persistent");
    let row = insert(&runtime, &owner, &stored).await;
    let directory = runtime.directory(&row.id);
    let base = firemage_wire::vm_spec_revision(&stored).unwrap();
    let candidate = spec(oci("2"), "persistent");

    // Without If-Match an edit made during the pull would otherwise be overwritten.
    stage_next(&runtime, &row.id, &candidate, b"new");
    let mut edited = stored.clone();
    edited.memory_mib = stored.memory_mib * 2;
    runtime.update(&owner, &row.id, edited).await.unwrap();
    let error = runtime
        .commit_rebuild(&owner, &row.id, candidate.clone(), &base)
        .await
        .unwrap_err();
    assert!(error.is::<crate::edit::VmRevisionConflict>(), "{error}");
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"old"
    );
    assert!(!directory.join(NEXT_DISK).exists() && !directory.join(NEXT_RECORD).exists());

    let row = firemage_queries::vm(&runtime.db, &owner, &row.id)
        .await
        .unwrap();
    let base = firemage_wire::vm_spec_revision(&serde_json::from_str(&row.spec).unwrap()).unwrap();
    stage_next(&runtime, &row.id, &candidate, b"new");
    firemage_queries::set_vm_state(&runtime.db, row.clone(), "running", None, None)
        .await
        .unwrap();
    let error = runtime
        .commit_rebuild(&owner, &row.id, candidate, &base)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("stop the VM"), "{error}");
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"old"
    );
    assert!(!directory.join(NEXT_DISK).exists());
}

#[tokio::test]
async fn rebuild_refuses_job_auto_start_running_vms_and_rejected_images() {
    let (_dir, runtime, owner) = fixture().await;
    let mut job = spec(oci("1"), "job");
    job.volumes.clear();
    let row = insert(&runtime, &owner, &job).await;
    let error = runtime
        .rebuild_vm_with_start(&owner, &row.id, None, None, true)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("does not start a run"),
        "{error}"
    );

    let mut persistent = spec(oci("1"), "persistent");
    persistent.name = "other".into();
    let row = insert(&runtime, &owner, &persistent).await;
    let local =
        serde_json::from_value(json!({"kind":"local","path":"/nonexistent/root.ext4"})).unwrap();
    assert!(
        runtime
            .rebuild_vm(&owner, &row.id, Some(local), None)
            .await
            .is_err()
    );
    let directory = runtime.directory(&row.id);
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"old"
    );
    assert!(!directory.join(NEXT_DISK).exists() && !directory.join(NEXT_RECORD).exists());
    firemage_queries::set_vm_state(&runtime.db, row.clone(), "running", None, None)
        .await
        .unwrap();
    let error = runtime
        .rebuild_vm(&owner, &row.id, None, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("stop the VM"), "{error}");
}

#[tokio::test]
async fn job_base_refresh_sets_the_stamp_and_keeps_finished_runs() {
    let (_dir, runtime, owner) = fixture().await;
    let mut stored = spec(oci("1"), "job");
    stored.volumes.clear();
    let row = insert(&runtime, &owner, &stored).await;
    let directory = runtime.directory(&row.id);
    std::fs::create_dir_all(directory.join("runs/finished")).unwrap();
    std::fs::write(directory.join("runs/finished/rootfs.ext4"), b"run data").unwrap();
    std::fs::write(directory.join("runs/finished/serial.log"), b"run log").unwrap();
    std::fs::write(directory.join("drive-obsolete.img"), b"old base drive").unwrap();
    let mut candidate = stored.clone();
    candidate.rootfs = Some(serde_json::from_value(oci("2")).unwrap());
    stage_next(&runtime, &row.id, &candidate, b"refreshed base");
    let base = firemage_wire::vm_spec_revision(&stored).unwrap();
    runtime
        .commit_rebuild(&owner, &row.id, candidate.clone(), &base)
        .await
        .unwrap();
    runtime
        .ensure_fresh_base(&row.id, &candidate)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"refreshed base"
    );
    assert_eq!(
        std::fs::read(directory.join("runs/finished/rootfs.ext4")).unwrap(),
        b"run data"
    );
    assert_eq!(
        std::fs::read(directory.join("runs/finished/serial.log")).unwrap(),
        b"run log"
    );
    assert!(!directory.join("drive-obsolete.img").exists());
    assert_eq!(
        std::fs::read_to_string(directory.join("base-stamp")).unwrap(),
        crate::runs::base_stamp(&candidate).unwrap()
    );
}

#[tokio::test]
async fn failed_job_pull_keeps_the_previous_base_and_stamp() {
    let (_dir, runtime, owner) = fixture().await;
    let mut stored = spec(oci("1"), "job");
    stored.volumes.clear();
    let row = insert(&runtime, &owner, &stored).await;
    let directory = runtime.directory(&row.id);
    runtime.ensure_base_stamp(&row.id, &stored).unwrap();
    let before = std::fs::read(directory.join("base-stamp")).unwrap();
    let rootfs = serde_json::from_value(serde_json::json!({"kind":"oci", "image":"127.0.0.1:9/unavailable:latest", "connection":{"route":{"mode":"direct"}}})).unwrap();
    assert!(
        runtime
            .rebuild_vm(&owner, &row.id, Some(rootfs), None)
            .await
            .is_err()
    );
    assert_eq!(
        std::fs::read(directory.join("rootfs.ext4")).unwrap(),
        b"old"
    );
    assert_eq!(std::fs::read(directory.join("base-stamp")).unwrap(), before);
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner, &row.id)
            .await
            .unwrap()
            .spec,
        row.spec
    );
    assert!(!directory.join(NEXT_DISK).exists());
}

#[tokio::test]
async fn disk_replacement_and_volume_deletion_reach_the_vm_log() {
    let (_dir, runtime, owner) = fixture().await;
    let definition = spec(oci("1"), "persistent");
    let row = insert(&runtime, &owner, &definition).await;
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    stage_next(&runtime, &row.id, &definition, b"replacement root");
    runtime.settle_rebuild(&row, &definition).await.unwrap();
    runtime
        .delete_volume(&owner, &row.id, "cache")
        .await
        .unwrap();
    let disk: Vec<_> = recorded
        .for_vm(&row.id)
        .into_iter()
        .filter(|(source, _)| *source == firemage_vm_log_layer::VmLogSource::Disk)
        .map(|(_, message)| message)
        .collect();
    assert_eq!(disk, ["rebuilt root disk swapped in", "volume deleted"]);
}
