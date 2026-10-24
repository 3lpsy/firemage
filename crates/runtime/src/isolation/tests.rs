use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;

/// Stray identity files are not reservations. Root also exercises allocation
/// under protected ancestors, since the production check correctly rejects `/tmp`.
#[tokio::test]
async fn stray_identity_files_are_ignored_when_allocating() {
    use std::os::unix::fs::PermissionsExt;
    let is_root = unsafe { libc::geteuid() } == 0;
    let dir = if is_root {
        tempfile::Builder::new()
            .prefix("firemage-isolation-test-")
            .tempdir_in("/var/lib")
            .unwrap()
    } else {
        tempfile::tempdir().unwrap()
    };
    let identities = dir.path().join("jailer-identities");
    std::fs::create_dir_all(&identities).unwrap();
    std::fs::set_permissions(&identities, std::fs::Permissions::from_mode(0o700)).unwrap();
    let reserved = uuid::Uuid::new_v4().to_string();
    std::fs::write(identities.join(&reserved), "2000000000\n").unwrap();
    std::fs::write(identities.join("foo.tmp"), "2000000001").unwrap();
    std::fs::write(identities.join(format!("{}.tmp", uuid::Uuid::new_v4())), "").unwrap();
    std::fs::write(identities.join(".lock"), "").unwrap();
    let used = super::identity::reserved_uids(&identities).unwrap();
    assert_eq!(used, std::collections::HashSet::from([2_000_000_000]));
    if !is_root {
        return;
    }
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            jailer_uid_base: Some(2_000_000_000),
            jailer_uid_count: Some(2),
            ..Default::default()
        },
    );
    assert_eq!(runtime.jail_uid(&reserved).unwrap(), 2_000_000_000);
    let fresh = uuid::Uuid::new_v4().to_string();
    assert_eq!(runtime.jail_uid(&fresh).unwrap(), 2_000_000_001);
    assert!(runtime.jail_uid(&uuid::Uuid::new_v4().to_string()).is_err());
}

#[tokio::test]
async fn file_limit_covers_disks_and_snapshot_memory() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    let mut spec: VmSpec =
        serde_json::from_value(json!({"name":"size", "memory_mib":256})).unwrap();
    let vm = runtime.define(&user.id, spec.clone()).await.unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    tokio::fs::create_dir_all(runtime.directory(&vm.id))
        .await
        .unwrap();
    let file = tokio::fs::File::create(runtime.directory(&vm.id).join("rootfs.ext4"))
        .await
        .unwrap();
    file.set_len(2 * 1024 * 1024 * 1024).await.unwrap();
    assert_eq!(
        runtime.jail_file_limit(&row, &spec).await.unwrap(),
        2 * 1024 * 1024 * 1024
    );
    spec.security.file_size_mib = Some(1024);
    assert!(runtime.jail_file_limit(&row, &spec).await.is_err());
    file.set_len(16 * 1024 * 1024).await.unwrap();
    spec.security.file_size_mib = None;
    assert_eq!(
        runtime.jail_file_limit(&row, &spec).await.unwrap(),
        320 * 1024 * 1024
    );
    // A serial cap above guest memory raises the floor by the cap plus the rotation margin.
    let mib = 1024 * 1024;
    assert_eq!(
        super::file_limit(&spec, [16 * mib], 512 * mib).unwrap(),
        576 * mib
    );
    spec.security.file_size_mib = Some(512);
    assert!(super::file_limit(&spec, [16 * mib], 512 * mib).is_err());
}

#[test]
fn managed_snapshots_reject_foreign_paths_traversal_and_symlinks() {
    use super::snapshots::resolve_path;
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    let expected = base.join("snapshot.state");
    assert_eq!(
        resolve_path(base, "snapshot.state").unwrap(),
        expected.to_str().unwrap()
    );
    assert_eq!(
        resolve_path(base, expected.to_str().unwrap()).unwrap(),
        expected.to_str().unwrap()
    );
    for path in [
        "/etc/shadow",
        "../snapshot.state",
        "nested/snapshot.state",
        "../other-vm/snapshots/snapshot.state",
        "snapshot.tmp",
    ] {
        assert!(resolve_path(base, path).is_err(), "{path}");
    }
    std::os::unix::fs::symlink("/etc/shadow", base.join("linked.state")).unwrap();
    assert!(resolve_path(base, "linked.state").is_err());
    std::fs::create_dir(base.join("directory.state")).unwrap();
    assert!(resolve_path(base, "directory.state").is_err());
    std::fs::write(&expected, "snapshot").unwrap();
    assert!(resolve_path(base, "snapshot.state").is_ok());
}

#[tokio::test]
async fn direct_modes_keep_typed_snapshots_in_private_managed_storage() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    for mode in ["trusted", "external"] {
        let row = firemage_queries::insert_vm(
            &db,
            &user.id,
            mode,
            json!({"name":mode,"security":{"mode":mode}}).to_string(),
            format!("/run/{mode}.sock"),
        )
        .await
        .unwrap();
        let (state, memory) = runtime
            .snapshot_paths(&row, "state.bin", "memory.bin")
            .await
            .unwrap();
        let base = runtime.directory(&row.id).join("snapshots");
        assert_eq!(std::path::Path::new(&state).parent().unwrap(), base);
        assert_eq!(std::path::Path::new(&memory).parent().unwrap(), base);
        assert_eq!(
            std::fs::metadata(&base).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(
            runtime
                .snapshot_paths(&row, "/etc/shadow", "memory.bin")
                .await
                .is_err()
        );
        assert!(
            runtime
                .snapshot_paths(&row, "same.bin", "same.bin")
                .await
                .is_err()
        );
    }
}

#[test]
fn filesystem_identity_follows_procfs_objects_without_trusting_link_text() {
    use std::os::fd::AsRawFd;
    let directory = tempfile::tempdir().unwrap();
    let file_path = directory.path().join("resource");
    let file = std::fs::File::create(&file_path).unwrap();
    let descriptor_path = std::path::PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    let alias = directory.path().join("alias");
    std::fs::hard_link(&file_path, &alias).unwrap();
    assert!(crate::process::is_same_file(&descriptor_path, &alias).unwrap());
    std::fs::remove_file(&file_path).unwrap();
    assert!(crate::process::is_same_file(&descriptor_path, &alias).unwrap());
    let other = directory.path().join("other");
    std::fs::write(&other, b"").unwrap();
    assert!(!crate::process::is_same_file(&descriptor_path, &other).unwrap());
}

#[tokio::test]
async fn restore_requires_original_assets_without_recreating_boot_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let spec: VmSpec =
        serde_json::from_value(json!({"name":"resume", "userdata":"original script"})).unwrap();
    let vm = runtime.define(&user.id, spec.clone()).await.unwrap();
    let row = firemage_queries::vm(&db, &user.id, &vm.id).await.unwrap();
    let assets = runtime.directory(&vm.id);
    tokio::fs::create_dir_all(&assets).await.unwrap();
    for name in ["kernel", "rootfs.ext4", "seed.ext4"] {
        tokio::fs::write(assets.join(name), b"original bytes")
            .await
            .unwrap();
    }
    runtime.ensure_prepared_assets(&row, &spec).await.unwrap();
    assert_eq!(
        tokio::fs::read(assets.join("seed.ext4")).await.unwrap(),
        b"original bytes"
    );
    tokio::fs::remove_file(assets.join("seed.ext4"))
        .await
        .unwrap();
    assert!(
        runtime
            .ensure_prepared_assets(&row, &spec)
            .await
            .unwrap_err()
            .to_string()
            .contains("original prepared seed.ext4")
    );
    assert!(!assets.join("seed.ext4").exists());
}

#[test]
fn read_only_jail_resources_are_not_owned_by_the_jail_user() {
    use super::assets::resource_owner;
    assert_eq!(
        resource_owner(2_000_000_000, false),
        (0, 2_000_000_000, 0o440)
    );
    assert_eq!(
        resource_owner(2_000_000_000, true),
        (2_000_000_000, 2_000_000_000, 0o600)
    );
}

// Every overlapping entry is listed; ranges touching either end of the jailer range do not overlap.
#[test]
fn reserved_range_overlaps_list_every_entry() {
    use super::range::overlaps;
    let files = [
        (
            "/etc/passwd",
            "root:x:0:0::/root:/bin/sh\nalice:x:100005:100005::/home/alice:/bin/sh\n".to_owned(),
        ),
        ("/etc/group", "ops:x:100010:\nwheel:x:10:\n".to_owned()),
        (
            "/etc/subuid",
            "bob:99000:1000\ncarol:100999:10\nerin:101000:5\n".to_owned(),
        ),
        ("/etc/subgid", "\n".to_owned()),
    ];
    assert_eq!(
        overlaps(100000, 1000, &files).unwrap(),
        [
            "/etc/passwd: alice (100005)",
            "/etc/group: ops (100010)",
            "/etc/subuid: carol 100999+10",
        ]
    );
    let malformed = [("/etc/subgid", "dave:1\n".to_owned())];
    let error = overlaps(100000, 1000, &malformed).unwrap_err().to_string();
    assert!(
        error.contains("invalid subordinate identity file"),
        "{error}"
    );
}

// A VMM-written snapshot file larger than the guest could produce is refused and not kept.
#[tokio::test]
async fn snapshot_copies_out_of_the_jail_are_bounded() {
    use super::copy::{copy_private, snapshot_limits};
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("memory");
    std::fs::write(&source, vec![0u8; 4096]).unwrap();
    let destination = directory.path().join("copy");
    assert!(copy_private(&source, &destination, 4095).await.is_err());
    assert!(!destination.exists());
    copy_private(&source, &destination, 4096).await.unwrap();
    assert_eq!(std::fs::metadata(&destination).unwrap().len(), 4096);
    let spec: firemage_wire::VmSpec =
        serde_json::from_value(serde_json::json!({"name":"vm","memory_mib":128})).unwrap();
    assert_eq!(snapshot_limits(&spec).1, 128 * 1024 * 1024);
}
