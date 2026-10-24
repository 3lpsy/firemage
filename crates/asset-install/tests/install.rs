#![cfg(target_os = "linux")]
mod common;
use common::Fixture;
use firemage_asset_install::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn replace_removes_old_files_and_retains_executable_bits_and_symlinks() {
    let fixture = Fixture::new();
    let destination = fixture.guest.path().join("workspace/project");
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("old"), "stale").unwrap();
    fixture.archive(
        &[
            ("run", b"#!/bin/sh\n", 0o755),
            (".hidden", b"hidden", 0o644),
        ],
        &[("launch", "run")],
    );
    fixture
        .install(vec![fixture.entry(AssetInstallKind::Git)])
        .unwrap();
    assert!(!destination.join("old").exists());
    assert_eq!(
        fs::read(destination.join("launch")).unwrap(),
        b"#!/bin/sh\n"
    );
    assert_eq!(
        fs::metadata(destination.join("run"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(destination.join(".hidden").is_file());
    assert!(destination.join(".git/HEAD").is_file());
}

#[test]
fn overlay_keeps_extras_but_replaces_git_metadata_as_a_unit() {
    let fixture = Fixture::new();
    let destination = fixture.guest.path().join("workspace/project");
    fs::create_dir_all(destination.join(".git")).unwrap();
    fs::write(destination.join(".git/old-config"), "old").unwrap();
    fs::write(destination.join("keep"), "guest-created").unwrap();
    fs::write(destination.join("replace"), "old").unwrap();
    fixture.archive(&[("replace", b"new", 0o644)], &[]);
    let mut entry = fixture.entry(AssetInstallKind::Git);
    entry.directory_mode = AssetDirectoryMode::Overlay;
    fixture.install(vec![entry]).unwrap();
    assert_eq!(
        fs::read(destination.join("keep")).unwrap(),
        b"guest-created"
    );
    assert_eq!(fs::read(destination.join("replace")).unwrap(), b"new");
    assert!(!destination.join(".git/old-config").exists());
    assert!(destination.join(".git/HEAD").exists());
}

#[test]
fn once_preserves_guest_changes_across_cache_changes_and_row_reordering() {
    let fixture = Fixture::new();
    fs::write(fixture.seed.path().join("input"), "initial").unwrap();
    let mut entry = fixture.entry(AssetInstallKind::File);
    entry.install = AssetInstallPolicy::Once;
    fixture.install(vec![entry.clone()]).unwrap();
    let path = fixture.guest.path().join("workspace/project");
    fs::write(&path, "guest edits").unwrap();
    entry.source = "new-generation".into();
    fs::write(fixture.seed.path().join(&entry.source), "updated remote").unwrap();
    let mut other = fixture.entry(AssetInstallKind::File);
    other.attachment_id = "00000000-0000-0000-0000-000000000003".into();
    other.destination = "/workspace/other".into();
    fixture.install(vec![other, entry.clone()]).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"guest edits");
    entry.attachment_id = "00000000-0000-0000-0000-000000000004".into();
    fixture.install(vec![entry]).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"updated remote");
}

#[test]
fn failed_install_does_not_record_success_and_fresh_disk_installs_again() {
    let fixture = Fixture::new();
    let mut entry = fixture.entry(AssetInstallKind::Git);
    entry.install = AssetInstallPolicy::Once;
    fs::write(fixture.seed.path().join("input"), "not a tar").unwrap();
    assert!(fixture.install(vec![entry.clone()]).is_err());
    let receipts = fixture.guest.path().join(RECEIPT_DIRECTORY);
    assert!(fs::read_dir(receipts).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".done")
    }));
    fixture.archive(&[("file", b"ok", 0o644)], &[]);
    fixture.install(vec![entry.clone()]).unwrap();
    let fresh = tempfile::tempdir().unwrap();
    install(
        &AssetInstallManifest {
            version: 1,
            maximum_bytes: 1024 * 1024,
            entries: vec![entry],
        },
        fixture.seed.path(),
        fresh.path(),
    )
    .unwrap();
    assert_eq!(
        fs::read(fresh.path().join("workspace/project/file")).unwrap(),
        b"ok"
    );
}

#[test]
fn rejects_overlapping_and_reserved_destinations_before_installing() {
    let fixture = Fixture::new();
    fs::write(fixture.seed.path().join("input"), "input").unwrap();
    let first = fixture.entry(AssetInstallKind::File);
    let mut nested = first.clone();
    nested.attachment_id = "00000000-0000-0000-0000-000000000003".into();
    nested.destination.push_str("/nested");
    assert!(fixture.install(vec![first, nested]).is_err());
    assert!(!fixture.guest.path().join("workspace").exists());
    for path in [
        "/",
        "/proc",
        "/firemage/input",
        "/var/lib/firemage",
        "/workspace/../outside",
    ] {
        let mut entry = fixture.entry(AssetInstallKind::File);
        entry.destination = path.into();
        assert!(fixture.install(vec![entry]).is_err(), "{path}");
    }
}

#[test]
fn supports_bounded_gnu_long_paths_and_links() {
    let fixture = Fixture::new();
    let name = format!("{}/file", "long".repeat(40));
    fixture.archive(&[(&name, b"content", 0o644)], &[("shortcut", &name)]);
    fixture
        .install(vec![fixture.entry(AssetInstallKind::Git)])
        .unwrap();
    assert_eq!(
        fs::read(fixture.guest.path().join("workspace/project").join(&name)).unwrap(),
        b"content"
    );
    let link = fixture.guest.path().join("workspace/project/shortcut");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        std::path::PathBuf::from(name)
    );
    assert_eq!(fs::read(link).unwrap(), b"content");
}
