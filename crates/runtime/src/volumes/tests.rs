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
            firecracker: Some("/opt/firecracker".into()),
            jailer: Some("/opt/jailer".into()),
            ..Default::default()
        },
    );
    (dir, runtime, user.id)
}
fn spec(volumes: serde_json::Value) -> VmSpec {
    serde_json::from_value(json!({
        "name":"cached","kind":"persistent","security":{"mode":"trusted"},
        "rootfs":{"kind":"oci","connection":{"route":{"mode":"direct"},"dns":"server"},"image":"example.com/app:1"},
        "drives":[{"id":"data","asset":{"kind":"remote","connection":{"route":{"mode":"direct"},"dns":"server"},"url":"https://example.com/data.img","sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}],
        "volumes": volumes
    }))
    .unwrap()
}
async fn insert(runtime: &Runtime, owner: &str, spec: &VmSpec) -> firemage_orm::vms::Model {
    firemage_queries::insert_vm(
        &runtime.db,
        owner,
        &spec.name,
        serde_json::to_string(spec).unwrap(),
        "/tmp/cached.sock".into(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn volumes_attach_as_writable_drives_with_a_seeded_mount_list() {
    let (_dir, runtime, owner) = fixture().await;
    let spec = spec(json!([{"name":"cache","size_mib":256,"guest_path":"/cache"}]));
    let row = insert(&runtime, &owner, &spec).await;
    let plan = runtime.launch_plan(&owner, &row.id).await.unwrap();
    let drives: Vec<_> = plan
        .calls
        .iter()
        .filter(|call| call.path.starts_with("/drives/"))
        .map(|call| call.path.as_str())
        .collect();
    assert_eq!(
        drives,
        [
            "/drives/rootfs",
            "/drives/seed",
            "/drives/data",
            "/drives/volume_cache"
        ]
    );
    let volume = &plan
        .calls
        .iter()
        .find(|call| call.path == "/drives/volume_cache")
        .unwrap()
        .body;
    assert_eq!(volume["is_read_only"], false);
    assert!(
        volume["path_on_host"]
            .as_str()
            .unwrap()
            .ends_with("/volume-cache.ext4")
    );
    assert!(
        plan.seed
            .iter()
            .any(|entry| entry.path == "firemage/volumes.json")
    );
    let names: Vec<_> = crate::isolation::writable_disks(&spec).collect();
    assert_eq!(
        names,
        ["rootfs.ext4", "drive-data.img", "volume-cache.ext4"]
    );
    let files = runtime.seed_files(&owner, &spec).await.unwrap();
    let list = &files
        .iter()
        .find(|file| file.path == "firemage/volumes.json")
        .unwrap();
    assert_eq!(list.mode, 0o600);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&list.content).unwrap(),
        json!([{"name":"cache","guest_path":"/cache"}])
    );
}

/// Needs e2fsprogs; skipped where `mkfs.ext4` is unavailable, like the run disk tests.
#[tokio::test]
async fn volumes_are_created_once_and_keep_their_size_until_deleted() {
    if std::process::Command::new("mkfs.ext4")
        .arg("-V")
        .output()
        .is_err()
    {
        eprintln!("skipping: e2fsprogs unavailable");
        return;
    }
    let (_dir, runtime, owner) = fixture().await;
    let spec = spec(json!([{"name":"cache","size_mib":64,"guest_path":"/cache"}]));
    let row = insert(&runtime, &owner, &spec).await;
    let disk = runtime.directory(&row.id).join("volume-cache.ext4");
    tokio::fs::create_dir_all(runtime.directory(&row.id))
        .await
        .unwrap();
    runtime.ensure_volumes(&row.id, &spec).await.unwrap();
    let inode = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&disk).unwrap());
    runtime.ensure_volumes(&row.id, &spec).await.unwrap();
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&disk).unwrap()),
        inode
    );

    // A disk with data grows in place and never shrinks; paths and new volumes are free.
    let mut grown = spec.clone();
    grown.volumes[0].size_mib = 128;
    runtime
        .update(&owner, &row.id, grown.clone())
        .await
        .unwrap();
    runtime.ensure_volumes(&row.id, &grown).await.unwrap();
    let metadata = std::fs::metadata(&disk).unwrap();
    assert_eq!(metadata.len(), 128 * 1024 * 1024);
    assert_eq!(std::os::unix::fs::MetadataExt::ino(&metadata), inode);
    assert!(runtime.ensure_volumes(&row.id, &spec).await.is_err());
    let error = runtime
        .update(&owner, &row.id, spec.clone())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cannot shrink"), "{error}");
    let mut removed = spec.clone();
    removed.volumes.clear();
    let error = runtime
        .update(&owner, &row.id, removed.clone())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("vm volume delete cached cache"),
        "{error}"
    );
    let mut moved = grown.clone();
    moved.volumes[0].guest_path = "/var/cache".into();
    moved.volumes.push(
        serde_json::from_value(json!({"name":"tmp","size_mib":64,"guest_path":"/scratch"}))
            .unwrap(),
    );
    runtime.update(&owner, &row.id, moved).await.unwrap();

    for name in ["../cache", "Cache", "rootfs"] {
        assert!(
            runtime.delete_volume(&owner, &row.id, name).await.is_err(),
            "{name}"
        );
    }
    assert!(runtime.delete_volume(&owner, &row.id, "tmp").await.is_err());
    runtime
        .delete_volume(&owner, &row.id, "cache")
        .await
        .unwrap();
    assert!(!disk.exists());
    runtime.update(&owner, &row.id, removed).await.unwrap();
}

#[tokio::test]
async fn volume_listing_reports_missing_disks_and_never_follows_links() {
    let (dir, runtime, owner) = fixture().await;
    let spec = spec(json!([{"name":"cache","size_mib":64,"guest_path":"/cache"}]));
    let row = insert(&runtime, &owner, &spec).await;
    let volumes = runtime.volumes(&owner, &row.id).await.unwrap();
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].guest_path, "/cache");
    assert_eq!(volumes[0].disk, None);
    let directory = runtime.directory(&row.id);
    std::fs::create_dir_all(&directory).unwrap();
    let elsewhere = dir.path().join("elsewhere.ext4");
    std::fs::write(&elsewhere, b"data").unwrap();
    std::os::unix::fs::symlink(&elsewhere, directory.join("volume-cache.ext4")).unwrap();
    let error = runtime.volumes(&owner, &row.id).await.unwrap_err();
    assert!(error.to_string().contains("not a regular file"), "{error}");
}

#[test]
fn new_drive_ids_must_suit_firecracker() {
    let mut candidate = spec(json!([]));
    candidate.drives[0].id = "data-1".into();
    candidate.validate().unwrap();
    assert!(candidate.ensure_drive_ids(None).is_err());
    let stored = candidate.clone();
    candidate.ensure_drive_ids(Some(&stored)).unwrap();
    candidate.drives[0].id = "data_1".into();
    candidate.ensure_drive_ids(None).unwrap();
}
