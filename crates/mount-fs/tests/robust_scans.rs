use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Coordinator, Endpoint, OperationContext};
use firemage_mount_types::{
    ConflictPolicy, Direction, Limits, Permissions, RelativePath, ScanIssueCode,
};
use std::{
    fs,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::Path,
};

fn endpoint(root: &Path, limits: &Limits) -> FilesystemEndpoint {
    FilesystemEndpoint::open(root, limits.clone(), Permissions::default()).unwrap()
}
fn path(bytes: &[u8]) -> RelativePath {
    RelativePath::new(bytes).unwrap()
}

#[test]
fn oversized_entries_preserve_both_sides_and_do_not_block_siblings() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&guest).unwrap();
    let limits = Limits {
        max_file_bytes: 32,
        ..Limits::default()
    };
    fs::write(source.join("large"), b"original").unwrap();
    let (mut s, mut g) = (endpoint(&source, &limits), endpoint(&guest, &limits));
    let mut c =
        Coordinator::open(&root.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    fs::File::create(source.join("large"))
        .unwrap()
        .set_len(1 << 40)
        .unwrap();
    fs::write(source.join("healthy"), b"new").unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert_eq!(fs::read(guest.join("large")).unwrap(), b"original");
    assert_eq!(fs::read(guest.join("healthy")).unwrap(), b"new");
    assert_eq!(s.scan_issues()[0].code, ScanIssueCode::FileTooLarge);
    assert!(s.deferred_paths().is_empty());
    fs::write(source.join("large"), b"recovered").unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    assert_eq!(fs::read(guest.join("large")).unwrap(), b"recovered");
    assert!(s.scan_issues().is_empty());
}

#[test]
fn deep_paths_protect_the_nearest_representable_ancestor() {
    let root = tempfile::tempdir().unwrap();
    let mut directory = root.path().to_owned();
    for _ in 0..129 {
        directory.push("d");
        fs::create_dir(&directory).unwrap();
    }
    fs::write(root.path().join("healthy"), b"ok").unwrap();
    let mut fs = endpoint(root.path(), &Limits::default());
    let manifest = fs.scan().unwrap();
    assert!(manifest.contains_key(&path(b"healthy")));
    assert_eq!(fs.skipped().len(), 1);
    assert_eq!(fs.skipped()[0].depth(), 128);
    assert!(!manifest.contains_key(&fs.skipped()[0]));
    assert_eq!(fs.scan_issues()[0].code, ScanIssueCode::PathLimit);
}

#[test]
fn issue_display_cap_never_truncates_protected_paths() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..80 {
        fs::File::create(root.path().join(format!("large-{index:03}")))
            .unwrap()
            .set_len(2)
            .unwrap();
    }
    let limits = Limits {
        max_file_bytes: 1,
        ..Limits::default()
    };
    let mut fs = endpoint(root.path(), &limits);
    assert!(fs.scan().unwrap().is_empty());
    assert_eq!(fs.scan_issues().len(), 64);
    assert_eq!(fs.skipped().len(), 80);
    let mut capped = endpoint(
        root.path(),
        &Limits {
            max_entries: 70,
            ..limits
        },
    );
    assert!(capped.scan().is_err());
}

#[test]
fn digest_cache_avoids_idle_hashes_and_detects_same_length_rewrites() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits::default();
    let filename = std::ffi::OsString::from_vec(vec![b'f', 0xff]);
    fs::write(root.path().join(&filename), vec![b'a'; 65536]).unwrap();
    let context = OperationContext::new(&limits, None).unwrap();
    let mut fs = endpoint(root.path(), &limits);
    fs.set_operation_context(Some(context.clone()));
    let first = fs.scan().unwrap();
    let hashed = context.activity().unwrap().bytes_hashed;
    assert_eq!(hashed, 65536);
    assert_eq!(fs.scan_cached().unwrap(), first);
    assert_eq!(context.activity().unwrap().bytes_hashed, hashed);
    fs::write(root.path().join(&filename), vec![b'b'; 65536]).unwrap();
    let second = fs.scan().unwrap();
    assert_ne!(second, first);
    assert_eq!(context.activity().unwrap().bytes_hashed, hashed * 2);
    assert!(second.contains_key(&path(&[b'f', 0xff])));
}

#[test]
fn descriptor_endpoints_watch_changes_without_consuming_dirty_state() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("nested")).unwrap();
    fs::write(root.path().join("nested/file"), b"old").unwrap();
    let directory = fs::File::open(root.path()).unwrap();
    let mut fs = FilesystemEndpoint::from_directory(
        directory.into(),
        Limits::default(),
        Permissions::default(),
    )
    .unwrap();
    assert!(fs.is_dirty().unwrap());
    fs.scan().unwrap();
    assert!(!fs.is_dirty().unwrap());
    fs::write(root.path().join("nested/file"), b"new").unwrap();
    assert!(fs.is_dirty().unwrap());
    assert!(fs.is_dirty().unwrap());
    fs.scan().unwrap();
    assert!(!fs.is_dirty().unwrap());
}

#[test]
fn changed_directory_names_are_deferred_while_stable_siblings_are_observed() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..260 {
        fs::write(root.path().join(format!("{index:03}")), b"ok").unwrap();
    }
    let mut fs = endpoint(root.path(), &Limits::default());
    let mut changed = false;
    let added = std::ffi::OsString::from_vec(b"added\xff".to_vec());
    let manifest = fs
        .scan_with_work(false, &mut |_| {
            if !changed {
                fs::remove_file(root.path().join("000"))?;
                fs::write(root.path().join(&added), b"new")?;
                changed = true;
            }
            Ok(())
        })
        .unwrap();
    assert!(manifest.contains_key(&path(b"259")));
    assert!(!manifest.contains_key(&path(b"000")));
    assert!(fs.skipped().contains(&path(b"000")));
    assert!(fs.deferred_paths().contains(&path(b"000")));
    assert!(!manifest.contains_key(&path(b"added\xff")));
    assert!(fs.skipped().contains(&path(b"added\xff")));
    assert!(fs.deferred_paths().contains(&path(b"added\xff")));
    assert_eq!(manifest.len(), 259);
    assert!(
        fs.scan_issues()
            .iter()
            .any(|issue| issue.code == ScanIssueCode::Changed)
    );
}

#[test]
fn sparse_files_keep_logical_contents_without_allocating_holes() {
    use std::io::{Seek, SeekFrom, Write};
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let guest = root.path().join("guest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&guest).unwrap();
    let mut file = fs::File::create(source.join("sparse")).unwrap();
    file.set_len(4 * 1024 * 1024).unwrap();
    file.seek(SeekFrom::Start(1024 * 1024)).unwrap();
    file.write_all(b"data").unwrap();
    let limits = Limits::default();
    let (mut s, mut g) = (endpoint(&source, &limits), endpoint(&guest, &limits));
    let mut c =
        Coordinator::open(&root.path().join("state"), limits, ConflictPolicy::HostWins).unwrap();
    c.synchronize("vm", &mut s, &mut g, Direction::Bidirectional)
        .unwrap();
    let metadata = fs::metadata(guest.join("sparse")).unwrap();
    assert_eq!(metadata.len(), 4 * 1024 * 1024);
    assert!(metadata.blocks() * 512 < 256 * 1024);
    assert_eq!(
        fs::read(source.join("sparse")).unwrap(),
        fs::read(guest.join("sparse")).unwrap()
    );
}

#[test]
fn unsafe_symlink_replacement_is_a_local_change_and_is_preserved() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("target"), b"safe").unwrap();
    symlink("target", root.path().join("link")).unwrap();
    let mut fs = endpoint(root.path(), &Limits::default());
    let link = path(b"link");
    let before = fs.scan().unwrap().remove(&link).unwrap();
    fs::remove_file(root.path().join("link")).unwrap();
    symlink("/outside", root.path().join("link")).unwrap();
    let error = fs.remove(&link, &before).unwrap_err();
    assert!(firemage_mount_sync::is_changed(&error));
    assert_eq!(
        fs::read_link(root.path().join("link")).unwrap(),
        Path::new("/outside")
    );
    assert_eq!(fs::read(root.path().join("target")).unwrap(), b"safe");
}

#[test]
fn replaced_ancestor_during_child_scan_is_deferred_after_descriptor_reopen() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("parent/child")).unwrap();
    for index in 0..260 {
        fs::write(root.path().join(format!("parent/child/{index:03}")), b"old").unwrap();
    }
    fs::write(root.path().join("healthy"), b"ok").unwrap();
    let mut endpoint = endpoint(root.path(), &Limits::default());
    let mut replaced = false;
    let manifest = endpoint
        .scan_with_work(false, &mut |_| {
            if !replaced {
                fs::rename(root.path().join("parent"), root.path().join("old"))?;
                fs::create_dir(root.path().join("parent"))?;
                fs::write(root.path().join("parent/new"), b"replacement")?;
                replaced = true;
            }
            Ok(())
        })
        .unwrap();
    assert!(replaced);
    assert!(endpoint.deferred_paths().contains(&path(b"parent")));
    assert!(manifest.contains_key(&path(b"healthy")));
    assert!(
        !manifest
            .keys()
            .any(|entry| entry == &path(b"parent") || entry.is_descendant_of(&path(b"parent")))
    );
    assert_eq!(
        fs::read(root.path().join("parent/new")).unwrap(),
        b"replacement"
    );
}
