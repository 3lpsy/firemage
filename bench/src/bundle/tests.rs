use super::manifest::{ENGINE_BINARIES, GUEST_BINARIES};
use super::*;
use crate::control::MARKER;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const SOURCE: &str = "0123456789abcdef0123456789abcdef01234567";
const TOOLCHAIN: (&str, &str) = ("rustc 1.99.1", "registry.example/toolchain@sha256:00");

fn populate(bundle: &Path) {
    for name in ENGINE_BINARIES.iter().chain(&GUEST_BINARIES) {
        fs::write(bundle.join(name), format!("#!/bin/sh\necho {name}\n")).unwrap();
        fs::set_permissions(bundle.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn manifests_bind_every_file_and_refuse_changes() {
    let bundle = tempfile::tempdir().unwrap();
    populate(bundle.path());
    let manifest = write_manifest(bundle.path(), SOURCE, TOOLCHAIN).unwrap();
    assert_eq!(bundle_manifest(bundle.path()).unwrap(), manifest);
    assert_eq!(manifest["baseline"], BASELINE);
    fs::write(bundle.path().join("firemage"), "changed").unwrap();
    assert!(
        bundle_manifest(bundle.path())
            .unwrap_err()
            .message
            .contains("checksum mismatch")
    );
    assert!(write_manifest(bundle.path(), "HEAD", TOOLCHAIN).is_err());
}

#[test]
fn manifests_refuse_extra_files_and_missing_execute_bits() {
    let bundle = tempfile::tempdir().unwrap();
    populate(bundle.path());
    let mut manifest = write_manifest(bundle.path(), SOURCE, TOOLCHAIN).unwrap();
    fs::set_permissions(
        bundle.path().join("firemage-guest"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(
        bundle_manifest(bundle.path())
            .unwrap_err()
            .message
            .contains("not executable")
    );
    manifest["files"]["extra"] = serde_json::json!({"size": 0, "sha256": ""});
    fs::write(
        bundle.path().join("benchmark.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(
        bundle_manifest(bundle.path())
            .unwrap_err()
            .message
            .contains("allowlist")
    );
}

#[test]
fn staging_copies_verified_bytes_and_cleans_up() {
    let source = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    populate(source.path());
    let manifest = write_manifest(source.path(), SOURCE, TOOLCHAIN).unwrap();
    let staged = Staged::create(source.path(), &manifest, parent.path()).unwrap();
    assert!(staged.root.join(MARKER).exists());
    assert_eq!(bundle_manifest(&staged.bundle).unwrap(), manifest);
    let mode = fs::metadata(staged.bundle.join("firemage"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o555);
    staged.remove().unwrap();
    assert!(fs::read_dir(parent.path()).unwrap().next().is_none());
}
