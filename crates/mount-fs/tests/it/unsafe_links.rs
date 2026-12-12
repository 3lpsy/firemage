use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Limits, Permissions, RelativePath};

#[test]
fn absolute_and_escaping_symlinks_are_skipped_not_fatal() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".venv/bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/python3", root.path().join(".venv/bin/python")).unwrap();
    std::os::unix::fs::symlink("../../outside", root.path().join(".venv/escape")).unwrap();
    std::os::unix::fs::symlink("python", root.path().join(".venv/bin/python3")).unwrap();
    std::fs::write(root.path().join("main.py"), b"print()").unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let manifest = endpoint.scan().unwrap();
    let has = |path: &str| manifest.contains_key(&RelativePath::new(path.as_bytes()).unwrap());
    assert!(has("main.py"));
    assert!(has(".venv/bin"));
    assert!(!has(".venv/bin/python"));
    assert!(!has(".venv/escape"));
    // A relative link that resolves through a skipped link is skipped too.
    assert!(!has(".venv/bin/python3"));
    let skipped: Vec<_> = [".venv/bin/python", ".venv/bin/python3", ".venv/escape"]
        .map(|path| RelativePath::new(path.as_bytes()).unwrap())
        .into();
    assert_eq!(endpoint.skipped(), skipped);
}
