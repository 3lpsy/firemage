#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use firemage_asset_install::{
    FileInstallEntry, FileInstallManifest, RECEIPT_DIRECTORY, install_files,
};
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
};

fn manifest() -> FileInstallManifest {
    FileInstallManifest {
        version: 1,
        maximum_bytes: 1024,
        entries: vec![FileInstallEntry {
            source: "input".into(),
            destination: "/workspace/config".into(),
            uid: unsafe { libc::geteuid() },
            gid: unsafe { libc::getegid() },
            mode: 0o640,
        }],
    }
}

#[test]
fn direct_copies_replace_symlinks_and_hardlinks_without_changing_their_targets() {
    for hardlink in [false, true] {
        let guest = tempfile::tempdir().unwrap();
        let seed = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let original = outside.path().join("original");
        fs::write(&original, "outside").unwrap();
        fs::set_permissions(&original, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(seed.path().join("input"), "replacement").unwrap();
        let destination = guest.path().join("workspace/config");
        fs::create_dir(destination.parent().unwrap()).unwrap();
        if hardlink {
            fs::hard_link(&original, &destination).unwrap();
        } else {
            symlink(&original, &destination).unwrap();
        }
        let before = fs::metadata(&original).unwrap();
        let manifest = manifest();
        install_files(&manifest, seed.path(), guest.path()).unwrap();
        assert_eq!(fs::read(&original).unwrap(), b"outside");
        let after = fs::metadata(&original).unwrap();
        assert_eq!(
            (after.uid(), after.gid(), after.mode()),
            (before.uid(), before.gid(), before.mode())
        );
        assert_eq!(fs::read(&destination).unwrap(), b"replacement");
        let installed = fs::symlink_metadata(&destination).unwrap();
        assert!(installed.is_file());
        assert_eq!(
            (installed.uid(), installed.gid(), installed.mode() & 0o777),
            (manifest.entries[0].uid, manifest.entries[0].gid, 0o640)
        );
        assert_ne!(installed.ino(), before.ino());
    }
}

#[test]
fn direct_copies_reject_symlink_parents_and_seed_sources() {
    let guest = tempfile::tempdir().unwrap();
    let seed = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let original = outside.path().join("config");
    fs::write(&original, "outside").unwrap();
    fs::write(seed.path().join("input"), "replacement").unwrap();
    symlink(outside.path(), guest.path().join("workspace")).unwrap();
    assert!(install_files(&manifest(), seed.path(), guest.path()).is_err());
    assert_eq!(fs::read(&original).unwrap(), b"outside");
    fs::remove_file(guest.path().join("workspace")).unwrap();
    fs::remove_file(seed.path().join("input")).unwrap();
    symlink(&original, seed.path().join("input")).unwrap();
    assert!(install_files(&manifest(), seed.path(), guest.path()).is_err());
    assert!(!guest.path().join("workspace").exists());
    assert_eq!(fs::read(original).unwrap(), b"outside");
}

#[test]
fn direct_copy_publication_replaces_the_inode_and_repeats_on_every_boot() {
    let guest = tempfile::tempdir().unwrap();
    let seed = tempfile::tempdir().unwrap();
    fs::write(seed.path().join("input"), "initial").unwrap();
    let destination = guest.path().join("workspace/config");
    install_files(&manifest(), seed.path(), guest.path()).unwrap();
    let mut previous = fs::File::open(&destination).unwrap();
    fs::write(seed.path().join("input"), "new generation").unwrap();
    install_files(&manifest(), seed.path(), guest.path()).unwrap();
    let mut old = String::new();
    previous.read_to_string(&mut old).unwrap();
    assert_eq!(old, "initial");
    assert_eq!(fs::read(&destination).unwrap(), b"new generation");
    assert_ne!(
        previous.metadata().unwrap().ino(),
        fs::metadata(&destination).unwrap().ino()
    );
    assert!(
        fs::read_dir(guest.path().join(RECEIPT_DIRECTORY))
            .unwrap()
            .all(|entry| entry.unwrap().file_name() == "lock")
    );
    assert_eq!(
        fs::read_dir(destination.parent().unwrap()).unwrap().count(),
        1
    );
}

#[test]
fn complete_copy_manifest_is_validated_before_any_guest_mutation() {
    let guest = tempfile::tempdir().unwrap();
    let seed = tempfile::tempdir().unwrap();
    fs::write(seed.path().join("input"), "content").unwrap();
    for destination in [
        "/workspace/../outside",
        "/workspace/config/nested",
        "/workspace/config",
        "/firemage/input/file",
        "/var/lib/firemage/asset-installs/fake",
    ] {
        let mut manifest = manifest();
        let mut invalid = manifest.entries[0].clone();
        invalid.destination = destination.into();
        manifest.entries.push(invalid);
        assert!(
            install_files(&manifest, seed.path(), guest.path()).is_err(),
            "{destination}"
        );
        assert_eq!(fs::read_dir(guest.path()).unwrap().count(), 0);
    }
}

#[test]
fn failed_copy_preserves_the_previous_destination_and_numeric_ownership_is_applied() {
    let guest = tempfile::tempdir().unwrap();
    let seed = tempfile::tempdir().unwrap();
    let mut manifest = manifest();
    if unsafe { libc::geteuid() } == 0 {
        manifest.entries[0].uid = 12001;
        manifest.entries[0].gid = 12002;
    }
    fs::write(seed.path().join("input"), "initial").unwrap();
    install_files(&manifest, seed.path(), guest.path()).unwrap();
    let destination = guest.path().join("workspace/config");
    let before = fs::metadata(&destination).unwrap();
    assert_eq!(
        (before.uid(), before.gid()),
        (manifest.entries[0].uid, manifest.entries[0].gid)
    );
    manifest.maximum_bytes = 1;
    assert!(install_files(&manifest, seed.path(), guest.path()).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"initial");
    assert_eq!(fs::metadata(destination).unwrap().ino(), before.ino());
}
