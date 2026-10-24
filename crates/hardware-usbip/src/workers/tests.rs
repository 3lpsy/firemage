use super::{UsbWorkerIdentity, group::ensure_parent};

#[test]
fn worker_journal_rejects_unscoped_paths_and_missing_identity() {
    for parent in [
        "",
        "/",
        "/sys/fs/cgroup",
        "..",
        "parent/../other",
        "parent/.",
        "parent//child",
        "parent/",
        "a/b/c/d/e/f/g/h/i",
        "a\nb",
    ] {
        assert!(ensure_parent(parent).is_err(), "{parent:?}");
    }
    for parent in ["firemage", "delegated.slice/firemage"] {
        ensure_parent(parent).unwrap();
    }
    let mut saved = UsbWorkerIdentity {
        boot: uuid::Uuid::new_v4(),
        lease: uuid::Uuid::new_v4(),
        parent: "firemage".into(),
        inode: 1,
        filesystem: 1,
    };
    saved.ensure_valid().unwrap();
    saved.lease = uuid::Uuid::nil();
    assert!(saved.ensure_valid().is_err());
}
