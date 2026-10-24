#![cfg(target_os = "linux")]
mod common;
use common::Fixture;
use firemage_asset_install::*;
use std::{fs, io::Write, os::unix::fs::symlink};

#[test]
fn rejects_symlink_parents_and_seed_sources_without_touching_the_target() {
    let fixture = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("project"), "untouched").unwrap();
    symlink(outside.path(), fixture.guest.path().join("workspace")).unwrap();
    fs::write(fixture.seed.path().join("input"), "input").unwrap();
    assert!(
        fixture
            .install(vec![fixture.entry(AssetInstallKind::File)])
            .is_err()
    );
    assert_eq!(
        fs::read(outside.path().join("project")).unwrap(),
        b"untouched"
    );
    fs::remove_file(fixture.guest.path().join("workspace")).unwrap();
    fs::remove_file(fixture.seed.path().join("input")).unwrap();
    symlink(
        outside.path().join("project"),
        fixture.seed.path().join("input"),
    )
    .unwrap();
    assert!(
        fixture
            .install(vec![fixture.entry(AssetInstallKind::File)])
            .is_err()
    );
}

#[test]
fn overlay_replaces_matching_symlinks_without_following_them() {
    let fixture = Fixture::new();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("file"), "untouched").unwrap();
    let destination = fixture.guest.path().join("workspace/project");
    fs::create_dir_all(&destination).unwrap();
    symlink(outside.path(), destination.join("nested")).unwrap();
    fixture.archive(&[("nested/file", b"installed", 0o644)], &[]);
    let mut entry = fixture.entry(AssetInstallKind::Git);
    entry.directory_mode = AssetDirectoryMode::Overlay;
    fixture.install(vec![entry]).unwrap();
    assert_eq!(fs::read(outside.path().join("file")).unwrap(), b"untouched");
    assert_eq!(
        fs::read(destination.join("nested/file")).unwrap(),
        b"installed"
    );
    fs::remove_file(destination.join("nested/file")).unwrap();
    symlink(outside.path().join("file"), destination.join("nested/file")).unwrap();
    let mut again = fixture.entry(AssetInstallKind::Git);
    again.directory_mode = AssetDirectoryMode::Overlay;
    fixture.install(vec![again]).unwrap();
    assert_eq!(fs::read(outside.path().join("file")).unwrap(), b"untouched");
    assert_eq!(
        fs::read(destination.join("nested/file")).unwrap(),
        b"installed"
    );
}

#[test]
fn hostile_archive_does_not_replace_previous_directory() {
    let fixture = Fixture::new();
    let destination = fixture.guest.path().join("workspace/project");
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("keep"), "old").unwrap();
    for target in ["/etc/passwd", "../../escape", "missing"] {
        fixture.archive(&[], &[("bad", target)]);
        assert!(
            fixture
                .install(vec![fixture.entry(AssetInstallKind::Git)])
                .is_err()
        );
        assert_eq!(fs::read(destination.join("keep")).unwrap(), b"old");
    }
    for path in [".git/hooks/post-checkout", ".git/objects/info/alternates"] {
        fixture.archive(&[(path, b"bad", 0o755)], &[]);
        assert!(
            fixture
                .install(vec![fixture.entry(AssetInstallKind::Git)])
                .is_err()
        );
    }
}

#[test]
fn raw_traversal_entry_and_duplicate_paths_are_rejected() {
    let fixture = Fixture::new();
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(4);
    header.as_mut_bytes()[..9].copy_from_slice(b"../escape");
    header.set_cksum();
    let mut file = fs::File::create(fixture.seed.path().join("input")).unwrap();
    file.write_all(header.as_bytes()).unwrap();
    file.write_all(b"evil").unwrap();
    file.write_all(&vec![0; 2048]).unwrap();
    drop(file);
    assert!(
        fixture
            .install(vec![fixture.entry(AssetInstallKind::Git)])
            .is_err()
    );
    assert!(!fixture.guest.path().join("workspace/escape").exists());
    fixture.archive(
        &[("same", b"first", 0o644), ("same", b"second", 0o644)],
        &[],
    );
    assert!(
        fixture
            .install(vec![fixture.entry(AssetInstallKind::Git)])
            .is_err()
    );
}

#[test]
fn expanded_byte_budget_is_shared_across_attachments() {
    let fixture = Fixture::new();
    fs::write(fixture.seed.path().join("input"), "four").unwrap();
    let first = fixture.entry(AssetInstallKind::File);
    let mut second = first.clone();
    second.attachment_id = "00000000-0000-0000-0000-000000000003".into();
    second.destination = "/workspace/other".into();
    let result = install(
        &AssetInstallManifest {
            version: 1,
            maximum_bytes: 7,
            entries: vec![first, second],
        },
        fixture.seed.path(),
        fixture.guest.path(),
    );
    assert!(result.is_err());
    assert!(!fixture.guest.path().join("workspace/other").exists());
}
