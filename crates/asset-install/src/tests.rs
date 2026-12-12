#![allow(unsafe_code)]
use crate::directory::mode_with_execute;

#[test]
fn write_only_and_explicit_execute_modes_do_not_grant_other_classes_access() {
    assert_eq!(mode_with_execute(0o200, 0o111), 0o300);
    assert_eq!(mode_with_execute(0o200, 0o010), 0o200);
    assert_eq!(mode_with_execute(0o010, 0o111), 0o010);
    assert_eq!(mode_with_execute(0o010, 0), 0o010);
    assert_eq!(mode_with_execute(0, 0o111), 0);
}

fn overlay_fixture() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    crate::AssetInstallEntry,
) {
    let guest = tempfile::tempdir().unwrap();
    let seed = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(guest.path().join("workspace/project/.git")).unwrap();
    std::fs::write(guest.path().join("workspace/project/.git/old"), b"old").unwrap();
    std::fs::write(guest.path().join("workspace/project/keep"), b"guest data").unwrap();
    let entry = crate::AssetInstallEntry {
        attachment_id: "00000000-0000-0000-0000-000000000001".into(),
        asset_id: "00000000-0000-0000-0000-000000000002".into(),
        source: "input".into(),
        destination: "/workspace/project".into(),
        kind: crate::AssetInstallKind::Git,
        install: crate::AssetInstallPolicy::EveryStart,
        directory_mode: crate::AssetDirectoryMode::Overlay,
        uid: unsafe { libc::geteuid() },
        gid: unsafe { libc::getegid() },
        mode: 0o644,
    };
    (guest, seed, entry)
}

fn git_archive(seed: &std::path::Path, paths: &[&str]) {
    let mut archive = tar::Builder::new(std::fs::File::create(seed.join("input")).unwrap());
    for path in paths {
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o644);
        archive.append_data(&mut header, path, &b"new"[..]).unwrap();
    }
    archive.finish().unwrap();
}

#[test]
fn overlay_does_not_use_or_remove_sibling_staging_paths() {
    let (guest, seed, entry) = overlay_fixture();
    let stage_name = format!(".firemage-asset-{}", entry.receipt_key().unwrap());
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep"), b"unrelated").unwrap();
    let sibling = guest.path().join("workspace").join(&stage_name);
    std::os::unix::fs::symlink(outside.path(), &sibling).unwrap();
    git_archive(seed.path(), &[".git/HEAD", "file"]);
    crate::install(
        &crate::AssetInstallManifest {
            version: 1,
            maximum_bytes: 1024,
            entries: vec![entry],
        },
        seed.path(),
        guest.path(),
    )
    .unwrap();
    let destination = guest.path().join("workspace/project");
    assert_eq!(std::fs::read(destination.join("file")).unwrap(), b"new");
    assert_eq!(
        std::fs::read(destination.join("keep")).unwrap(),
        b"guest data"
    );
    assert!(!destination.join(".git/old").exists());
    assert!(!destination.join(stage_name).exists());
    assert_eq!(std::fs::read_link(sibling).unwrap(), outside.path());
    assert_eq!(
        std::fs::read(outside.path().join("keep")).unwrap(),
        b"unrelated"
    );
}

#[test]
fn overlay_rejects_archive_collision_with_private_stage_before_publication() {
    let (guest, seed, entry) = overlay_fixture();
    let collision = format!(".firemage-asset-{}/file", entry.receipt_key().unwrap());
    git_archive(seed.path(), &[".git/HEAD", "file", &collision]);
    let result = crate::install(
        &crate::AssetInstallManifest {
            version: 1,
            maximum_bytes: 1024,
            entries: vec![entry],
        },
        seed.path(),
        guest.path(),
    );
    assert!(format!("{:#}", result.unwrap_err()).contains("staging directory"));
    let destination = guest.path().join("workspace/project");
    assert_eq!(std::fs::read(destination.join(".git/old")).unwrap(), b"old");
    assert!(!destination.join("file").exists());
    assert!(!destination.join(collision).exists());
}
