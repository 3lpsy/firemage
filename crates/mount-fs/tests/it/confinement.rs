#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, EntryKind, Limits, Permissions, RelativePath};
use sha2::{Digest, Sha256};
use std::os::unix::fs::{MetadataExt, symlink};

fn endpoint(path: &std::path::Path) -> FilesystemEndpoint {
    FilesystemEndpoint::open(path, Limits::default(), Permissions::default()).unwrap()
}
fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes()).unwrap()
}
fn file(bytes: &[u8]) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}

#[test]
fn refuses_outside_links_and_symlink_traversal() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let outside = temp.path().join("secret");
    std::fs::write(&outside, b"untouched").unwrap();
    std::fs::hard_link(&outside, root.join("link")).unwrap();
    let mut fs = endpoint(&root);
    assert!(fs.scan().unwrap().is_empty());
    assert_eq!(fs.skipped(), [path("link")]);
    std::fs::remove_file(root.join("link")).unwrap();
    symlink(temp.path(), root.join("outside")).unwrap();
    assert!(
        fs.apply(
            &path("outside/secret"),
            None,
            &file(b"changed"),
            &mut b"changed".as_slice()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(outside).unwrap(), b"untouched");
}

#[test]
fn verifies_bytes_before_replacement_and_preserves_external_inode() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("file"), b"old").unwrap();
    let mut fs = endpoint(temp.path());
    let old = fs.scan().unwrap()[&path("file")].clone();
    let old_inode = std::fs::metadata(temp.path().join("file")).unwrap().ino();
    assert!(
        fs.apply(
            &path("file"),
            Some(&old),
            &file(b"new"),
            &mut b"bad".as_slice()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(temp.path().join("file")).unwrap(), b"old");
    fs.apply(
        &path("file"),
        Some(&old),
        &file(b"new"),
        &mut b"new".as_slice(),
    )
    .unwrap();
    assert_ne!(
        old_inode,
        std::fs::metadata(temp.path().join("file")).unwrap().ino()
    );
    assert_eq!(std::fs::read(temp.path().join("file")).unwrap(), b"new");
}

#[test]
fn safe_relative_symlinks_round_trip_without_following() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("dir")).unwrap();
    let mut fs = endpoint(temp.path());
    let link = Entry {
        kind: EntryKind::Symlink {
            target: b"../file".to_vec(),
        },
        mode: 0o777,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    };
    fs.apply(&path("dir/link"), None, &link, &mut std::io::empty())
        .unwrap();
    assert_eq!(fs.scan().unwrap()[&path("dir/link")].kind, link.kind);
    let escape = Entry {
        kind: EntryKind::Symlink {
            target: b"../../outside".to_vec(),
        },
        ..link
    };
    assert!(
        fs.apply(&path("dir/escape"), None, &escape, &mut std::io::empty())
            .is_err()
    );
}

#[test]
fn rejects_and_skips_composed_link_escape_and_cycles() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("deep")).unwrap();
    symlink("..", temp.path().join("deep/a")).unwrap();
    let mut fs = endpoint(temp.path());
    let link = Entry {
        kind: EntryKind::Symlink {
            target: b"deep/a/../outside".to_vec(),
        },
        mode: 0o777,
        hardlink: None,
        xattrs: Default::default(),
        modified_ns: None,
    };
    assert!(
        fs.apply(&path("link"), None, &link, &mut std::io::empty())
            .is_err()
    );
    // Existing escaping or looping links are left out of the scan instead of failing it.
    symlink("deep/a/../outside", temp.path().join("link")).unwrap();
    assert!(!fs.scan().unwrap().contains_key(&path("link")));
    assert_eq!(fs.skipped(), [path("link")]);
    std::fs::remove_file(temp.path().join("link")).unwrap();
    symlink("cycle", temp.path().join("cycle")).unwrap();
    assert!(!fs.scan().unwrap().contains_key(&path("cycle")));
    assert_eq!(fs.skipped(), [path("cycle")]);
}

#[test]
fn ignores_generated_trees_before_special_file_and_quota_checks() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("target")).unwrap();
    std::fs::write(temp.path().join("file"), b"visible").unwrap();
    let fifo = std::ffi::CString::new(
        temp.path()
            .join("target/socket")
            .as_os_str()
            .as_encoded_bytes(),
    )
    .unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for index in 0..10 {
        std::fs::write(temp.path().join(format!("target/{index}")), b"ignored").unwrap();
    }
    let limits = Limits {
        max_entries: 1,
        ..Limits::default()
    };
    let mut fs = FilesystemEndpoint::open(temp.path(), limits, Permissions::default())
        .unwrap()
        .with_ignores(&["target".into()])
        .unwrap();
    assert_eq!(fs.scan().unwrap().len(), 1);
}

#[test]
fn transfers_only_explicit_user_attributes() {
    let temp = tempfile::tempdir().unwrap();
    let mut permissions = Permissions::default();
    permissions.xattrs.push("user.test".into());
    let mut fs = FilesystemEndpoint::open(temp.path(), Limits::default(), permissions).unwrap();
    let mut desired = file(b"data");
    desired.xattrs.insert("user.test".into(), b"value".to_vec());
    desired
        .xattrs
        .insert("user.excluded".into(), b"hidden".to_vec());
    fs.apply(&path("file"), None, &desired, &mut b"data".as_slice())
        .unwrap();
    let scan = fs.scan().unwrap();
    assert_eq!(
        scan[&path("file")].xattrs.get("user.test").unwrap(),
        b"value"
    );
    assert!(!scan[&path("file")].xattrs.contains_key("user.excluded"));
    desired.xattrs.insert("security.capability".into(), vec![1]);
    assert!(
        fs.apply(&path("other"), None, &desired, &mut b"data".as_slice())
            .is_err()
    );
}

#[test]
fn concurrent_ancestor_swaps_never_follow_outside_symlinks() {
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("root");
    let outside = fixture.path().join("outside");
    let pivot = root.join("pivot");
    let parked = root.join("parked");
    std::fs::create_dir_all(&pivot).unwrap();
    std::fs::create_dir(&outside).unwrap();
    for name in ["read", "write"] {
        std::fs::write(pivot.join(name), b"inside").unwrap();
        std::fs::write(outside.join(name), b"secret").unwrap();
    }
    let before = std::fs::metadata(outside.join("write")).unwrap();
    let mut fs = endpoint(&root);
    let initial = fs.scan().unwrap();
    let read_path = path("pivot/read");
    let write_path = path("pivot/write");
    let read_entry = initial[&read_path].clone();
    let write_entry = initial[&write_path].clone();
    let stop = Arc::new(AtomicBool::new(false));
    let swaps = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Barrier::new(2));
    let (first_swap, observed_swap) = std::sync::mpsc::sync_channel(0);
    let attacker = {
        let stop = stop.clone();
        let swaps = swaps.clone();
        let started = started.clone();
        let outside = outside.clone();
        std::thread::spawn(move || {
            started.wait();
            for iteration in 0..4096 {
                std::fs::rename(&pivot, &parked).unwrap();
                symlink(&outside, &pivot).unwrap();
                swaps.fetch_add(1, Ordering::Release);
                if iteration == 0 {
                    first_swap.send(()).unwrap();
                }
                std::thread::yield_now();
                std::fs::remove_file(&pivot).unwrap();
                std::fs::rename(&parked, &pivot).unwrap();
                if stop.load(Ordering::Acquire) {
                    break;
                }
            }
        })
    };
    started.wait();
    observed_swap
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let mut leaked = false;
    for _ in 0..256 {
        let mut output = Vec::new();
        let _ = fs.read(&read_path, &read_entry, &mut output);
        leaked |= !output.is_empty() && output != b"inside";
        let _ = fs.apply(
            &write_path,
            Some(&write_entry),
            &write_entry,
            &mut &b"inside"[..],
        );
        let _ = fs.remove(&write_path, &write_entry);
        let _ = fs.apply(&write_path, None, &write_entry, &mut &b"inside"[..]);
        std::thread::yield_now();
    }
    stop.store(true, Ordering::Release);
    attacker.join().unwrap();
    assert!(swaps.load(Ordering::Acquire) > 0);
    assert!(!leaked, "an escaped read emitted outside content");
    assert_eq!(std::fs::read(outside.join("read")).unwrap(), b"secret");
    assert_eq!(std::fs::read(outside.join("write")).unwrap(), b"secret");
    let after = std::fs::metadata(outside.join("write")).unwrap();
    assert_eq!(
        (
            after.ino(),
            after.nlink(),
            after.mode(),
            after.ctime(),
            after.ctime_nsec()
        ),
        (
            before.ino(),
            before.nlink(),
            before.mode(),
            before.ctime(),
            before.ctime_nsec()
        )
    );
    assert_eq!(std::fs::read_dir(outside).unwrap().count(), 2);
}
