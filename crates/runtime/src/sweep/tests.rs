#![allow(unsafe_code)]
use super::{sweep_git_checkouts, sweep_oci_staging};
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn staging_sweep_removes_only_staging_directories() {
    let root = tempfile::tempdir().unwrap();
    let vm = root.path().join("vm");
    let outside = root.path().join("outside");
    for directory in [
        vm.join(".firemage-oci-crashed/rootfs/usr"),
        vm.join("runs/.firemage-oci-nested"),
        outside.clone(),
    ] {
        std::fs::create_dir_all(directory).unwrap();
    }
    std::fs::write(vm.join(".firemage-oci-crashed/rootfs/usr/file"), b"x").unwrap();
    std::fs::write(vm.join(".firemage-oci-file"), b"keep").unwrap();
    std::fs::write(vm.join("rootfs.ext4"), b"disk").unwrap();
    std::fs::write(outside.join("kept"), b"keep").unwrap();
    symlink(&outside, vm.join(".firemage-oci-link")).unwrap();
    sweep_oci_staging(&vm, None);
    assert!(!vm.join(".firemage-oci-crashed").exists());
    for kept in [".firemage-oci-file", ".firemage-oci-link", "rootfs.ext4"] {
        assert!(vm.join(kept).symlink_metadata().is_ok(), "{kept}");
    }
    assert!(vm.join("runs/.firemage-oci-nested").is_dir());
    assert!(outside.join("kept").is_file());
}

#[test]
fn staging_sweep_logs_and_continues_when_a_tree_resists_removal() {
    let root = tempfile::tempdir().unwrap();
    let vm = root.path().join("vm");
    let locked = vm.join(".firemage-oci-locked");
    std::fs::create_dir_all(locked.join("inner")).unwrap();
    std::fs::write(locked.join("inner/file"), b"x").unwrap();
    std::fs::create_dir(vm.join(".firemage-oci-open")).unwrap();
    let read_only = std::fs::Permissions::from_mode(0o555);
    std::fs::set_permissions(locked.join("inner"), read_only).unwrap();
    sweep_oci_staging(&vm, None);
    assert!(!vm.join(".firemage-oci-open").exists());
    // Root ignores directory modes; otherwise the read-only tree stays and is only logged.
    let is_root = unsafe { libc::geteuid() } == 0;
    assert_eq!(locked.exists(), !is_root);
    std::fs::set_permissions(locked.join("inner"), std::fs::Permissions::from_mode(0o755)).ok();
}

#[test]
fn git_checkout_sweep_removes_interrupted_checkouts() {
    let root = tempfile::tempdir().unwrap();
    let checkouts = root.path().join("git-checkouts");
    std::fs::create_dir_all(checkouts.join("checkout-crashed/.git/objects")).unwrap();
    std::fs::write(checkouts.join("checkout-crashed/README"), b"x").unwrap();
    sweep_git_checkouts(&checkouts);
    assert!(!checkouts.exists());
    // A data directory that never imported from Git has nothing to sweep.
    sweep_git_checkouts(&checkouts);
}
