use crate::Runtime;
use firemage_wire::{Asset, VmSpec};
use serde_json::json;

async fn fixture() -> (tempfile::TempDir, Runtime, String, firemage_orm::vms::Model) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "root-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            allow_trusted_vms: Some(true),
            ..Default::default()
        },
    );
    let spec: VmSpec = serde_json::from_value(json!({
        "name":"growing", "kind":"persistent", "security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"}, "image":"example.test/agent:1", "size_mib":32}
    }))
    .unwrap();
    let row = firemage_queries::insert_vm(
        &runtime.db,
        &owner,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        dir.path().join("vm.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    std::fs::create_dir_all(runtime.directory(&row.id)).unwrap();
    std::fs::write(runtime.directory(&row.id).join("rootfs.ext4"), b"unchanged").unwrap();
    std::fs::write(
        runtime.directory(&row.id).join("oci-init-version"),
        firemage_assets::OCI_INIT_VERSION,
    )
    .unwrap();
    (dir, runtime, owner, row)
}

fn sized(spec: &VmSpec, size: u64) -> VmSpec {
    let mut spec = spec.clone();
    let Some(Asset::Oci { size_mib, .. }) = &mut spec.rootfs else {
        panic!()
    };
    *size_mib = size;
    spec
}

#[tokio::test]
async fn stopped_size_edits_preserve_disk_and_enforce_owner_revision_image_and_registry() {
    let (_dir, runtime, owner, row) = fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let candidate = sized(&before, 65536);
    let revision = firemage_wire::vm_spec_revision(&before).unwrap();
    let other = firemage_queries::add_user(&runtime.db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    assert!(
        runtime
            .update(&other, &row.id, candidate.clone())
            .await
            .is_err()
    );
    assert!(
        runtime
            .update_if_match(&owner, &row.id, candidate.clone(), Some("stale"))
            .await
            .unwrap_err()
            .is::<crate::VmRevisionConflict>()
    );
    let saved = runtime
        .update_if_match(&owner, &row.id, candidate.clone(), Some(&revision))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(saved.spec.rootfs).unwrap(),
        serde_json::to_value(candidate.rootfs.clone()).unwrap()
    );
    assert_eq!(
        std::fs::read(runtime.directory(&row.id).join("rootfs.ext4")).unwrap(),
        b"unchanged"
    );
    assert!(
        runtime
            .update(&owner, &row.id, before.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("shrink")
    );
    for rootfs in [
        json!({"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example.test/agent:2","size_mib":65536}),
        json!({"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example.test/agent:1","size_mib":65536,
            "registry":{"token_realm":"https://registry.example/token"}}),
    ] {
        let mut changed = candidate.clone();
        changed.rootfs = Some(serde_json::from_value(rootfs).unwrap());
        assert!(
            runtime
                .update(&owner, &row.id, changed)
                .await
                .unwrap_err()
                .to_string()
                .contains("cannot shrink or be replaced")
        );
    }
    let fresh = firemage_queries::vm(&runtime.db, &owner, &row.id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<VmSpec>(&fresh.spec)
            .unwrap()
            .rootfs
            .map(|a| serde_json::to_value(a).unwrap()),
        candidate.rootfs.map(|a| serde_json::to_value(a).unwrap())
    );
}

#[tokio::test]
async fn stopped_rootfs_auth_rotation_preserves_disk_and_rejects_a_simultaneous_shrink() {
    let (_dir, runtime, owner, row) = fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let disk = runtime.directory(&row.id).join("rootfs.ext4");
    let mut authenticated = before.clone();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "pull-key", "fixture")
        .await
        .unwrap();
    let Some(Asset::Oci { registry, .. }) = &mut authenticated.rootfs else {
        unreachable!()
    };
    *registry = Some(firemage_wire::RegistryAccess {
        auth: Some(firemage_wire::RegistryAuth::Basic {
            username: "reader".into(),
            password_secret: "pull-key".into(),
        }),
        ..Default::default()
    });
    let result = runtime
        .converge(&owner, &row.id, authenticated.clone())
        .await
        .unwrap();
    assert_eq!(result.fields, ["rootfs.registry.auth"]);
    assert!(!result.live);
    assert!(
        runtime
            .converge(&owner, &row.id, authenticated.clone())
            .await
            .unwrap()
            .fields
            .is_empty()
    );

    let mut replacement = before.clone();
    let Some(Asset::Oci { size_mib, .. }) = &mut replacement.rootfs else {
        unreachable!()
    };
    *size_mib -= 1;
    assert!(
        runtime
            .converge(&owner, &row.id, replacement)
            .await
            .is_err()
    );
    let row = firemage_queries::vm(&runtime.db, &owner, &row.id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<VmSpec>(&row.spec).unwrap().rootfs,
        authenticated.rootfs
    );
    assert_eq!(
        runtime
            .converge(&owner, &row.id, before)
            .await
            .unwrap()
            .fields,
        ["rootfs.registry.auth"]
    );
    assert_eq!(std::fs::read(disk).unwrap(), b"unchanged");
}

#[tokio::test]
async fn growth_admission_rejects_live_states_active_sockets_and_nonregular_disks() {
    let (_dir, runtime, _owner, mut row) = fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let candidate = sized(&before, 64);
    for state in ["running", "paused", "ready", "starting", "stopping"] {
        row.state = state.into();
        assert!(
            runtime
                .ensure_rootfs_edit(&row, &before, &candidate)
                .await
                .is_err(),
            "{state}"
        );
    }
    row.state = "stopped".into();
    let listener = tokio::net::UnixListener::bind(&row.socket).unwrap();
    assert!(
        runtime
            .ensure_rootfs_edit(&row, &before, &candidate)
            .await
            .unwrap_err()
            .to_string()
            .contains("socket is still active")
    );
    drop(listener);
    let disk = runtime.directory(&row.id).join("rootfs.ext4");
    std::fs::remove_file(&disk).unwrap();
    std::os::unix::fs::symlink("missing", &disk).unwrap();
    assert!(
        runtime
            .ensure_rootfs_edit(&row, &before, &candidate)
            .await
            .unwrap_err()
            .to_string()
            .contains("regular file")
    );
}

#[tokio::test]
async fn growth_requires_the_explicit_jailer_file_limit_to_cover_the_requested_capacity() {
    let (_dir, runtime, _owner, row) = fixture().await;
    let mut before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    before.security.mode = firemage_wire::IsolationMode::Jailed;
    before.security.file_size_mib = Some(32768);
    let mut candidate = sized(&before, 65536);
    let error = runtime
        .ensure_rootfs_edit(&row, &before, &candidate)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("file_size_mib must cover"),
        "{error:#}"
    );
    candidate.security.file_size_mib = Some(65536);
    runtime
        .ensure_rootfs_edit(&row, &before, &candidate)
        .await
        .unwrap();
    candidate.security.file_size_mib = None;
    runtime
        .ensure_rootfs_edit(&row, &before, &candidate)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(runtime.directory(&row.id).join("rootfs.ext4")).unwrap(),
        b"unchanged"
    );
}

#[tokio::test]
async fn growth_invalidates_old_memory_snapshots_and_keeps_new_provenance() {
    let (dir, runtime, _owner, row) = fixture().await;
    let mut before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    // Jailed snapshots always record provenance, even without networking or guest control.
    before.security.mode = firemage_wire::IsolationMode::Jailed;
    let mut row = row;
    row.spec = serde_json::to_string(&before).unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    firemage_assets::ext4(
        &source,
        &runtime.directory(&row.id).join("rootfs.ext4"),
        32,
        "rootfs",
    )
    .await
    .unwrap();
    let state = dir.path().join("state");
    let memory = dir.path().join("memory");
    std::fs::write(&state, b"state").unwrap();
    std::fs::write(&memory, b"memory").unwrap();
    let (state, memory) = (state.to_str().unwrap(), memory.to_str().unwrap());
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    assert!(runtime.rootfs_generation(&row.id).unwrap().is_none());
    let candidate = sized(&before, 64);
    row.spec = serde_json::to_string(&candidate).unwrap();
    runtime.ensure_rootfs_size(&row, &candidate).await.unwrap();
    let generation = runtime.rootfs_generation(&row.id).unwrap().unwrap();
    assert!(
        !runtime
            .is_rootfs_growth_required(&row.id, &candidate)
            .unwrap()
    );
    assert!(
        runtime
            .ensure_snapshot(&row, state, memory)
            .await
            .unwrap_err()
            .to_string()
            .contains("snapshot provenance")
    );
    runtime.record_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_snapshot(&row, state, memory).await.unwrap();
    runtime.ensure_rootfs_size(&row, &candidate).await.unwrap();
    assert_eq!(
        runtime.rootfs_generation(&row.id).unwrap().as_deref(),
        Some(generation.as_str())
    );
}

#[tokio::test]
async fn invalid_filesystem_blocks_cold_launch_before_process_creation() {
    let (_dir, runtime, _owner, row) = fixture().await;
    let spec: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let disks = runtime.persistent_disks(&row.id, &spec);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&disks.root)
        .unwrap()
        .set_len(32 * 1024 * 1024)
        .unwrap();
    let error = runtime
        .launch_process(&row, &spec, &disks, false)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("root disk is not ext4"),
        "{error:#}"
    );
    assert!(!runtime.children.lock().await.contains_key(&row.id));
    assert!(runtime.rootfs_generation(&row.id).unwrap().is_none());
}

#[tokio::test]
async fn pending_growth_blocks_memory_snapshot_launch_before_process_creation() {
    let (dir, runtime, _owner, row) = fixture().await;
    let before: VmSpec = serde_json::from_str(&row.spec).unwrap();
    let spec = sized(&before, 64);
    let disks = runtime.persistent_disks(&row.id, &spec);
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    firemage_assets::ext4(&source, &disks.root, 32, "rootfs")
        .await
        .unwrap();
    for name in ["kernel", "seed.ext4"] {
        std::fs::write(runtime.directory(&row.id).join(name), b"prepared").unwrap();
    }
    let error = runtime
        .launch_process(&row, &spec, &disks, true)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("root disk growth is pending"),
        "{error:#}"
    );
    assert!(!runtime.children.lock().await.contains_key(&row.id));
    assert_eq!(
        std::fs::metadata(&disks.root).unwrap().len(),
        32 * 1024 * 1024
    );
}
