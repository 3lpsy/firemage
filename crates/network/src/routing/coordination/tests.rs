#![allow(unsafe_code)]
use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
#[ignore = "requires unprivileged user/network namespaces"]
fn protected_lock_preserves_inode_and_rejects_substitution() {
    if std::env::var_os("FIREMAGE_ROUTING_LOCK_TEST_CHILD").is_none() {
        let output = std::process::Command::new("unshare").args(["--user", "--map-root-user", "--net"])
            .arg(std::env::current_exe().unwrap()).args(["--exact", "routing::coordination::tests::protected_lock_preserves_inode_and_rejects_substitution", "--ignored", "--nocapture"])
            .env("FIREMAGE_ROUTING_LOCK_TEST_CHILD", "1").output().unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let fixture = tempfile::tempdir().unwrap();
    let run = fixture.path().join("run");
    std::fs::create_dir(&run).unwrap();
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Doctor-style readiness does not create either protected directory or inode.
    assert!(open_at_root(fixture.path(), false).unwrap().is_none());
    assert!(!run.join("firemage-network").exists());
    let lock = open_at_root(fixture.path(), true).unwrap().unwrap();
    let metadata = lock.file.metadata().unwrap();
    assert_eq!(metadata.mode() & 0o7777, 0o600);
    assert_eq!(
        unsafe { libc::flock(lock.file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let second = open_at_root(fixture.path(), true).unwrap().unwrap();
    assert_eq!(second.file.metadata().unwrap().ino(), metadata.ino());
    assert_ne!(
        unsafe { libc::flock(second.file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let hardlink = lock.path.with_extension("hardlink");
    std::fs::hard_link(&lock.path, &hardlink).unwrap();
    assert!(lock.ensure_current().is_err());
    std::fs::remove_file(hardlink).unwrap();
    std::fs::set_permissions(&lock.path, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(lock.ensure_current().is_err());
    std::fs::set_permissions(&lock.path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let held = lock.path.with_extension("held");
    std::fs::rename(&lock.path, &held).unwrap();
    std::fs::write(&lock.path, b"").unwrap();
    std::fs::set_permissions(&lock.path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(lock.ensure_current().is_err());
    std::fs::remove_file(&lock.path).unwrap();
    symlink(&held, &lock.path).unwrap();
    assert!(open_at_root(fixture.path(), true).is_err());
    std::fs::remove_file(&lock.path).unwrap();
    std::fs::rename(held, &lock.path).unwrap();
    lock.ensure_current().unwrap();
    let directory = run.join("firemage-network");
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o775)).unwrap();
    assert!(lock.ensure_current().is_err());
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::rename(&directory, run.join("held-network")).unwrap();
    std::fs::create_dir(&directory).unwrap();
    assert!(lock.ensure_current().is_err());
}
