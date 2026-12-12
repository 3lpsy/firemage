use super::*;

// A 30 s audit keeps the backdated clocks below small enough for a freshly booted guest.
fn watcher(directory: &OwnedFd) -> Watcher {
    let mut watcher = Watcher::new(directory);
    watcher.set_audit(Duration::from_secs(30));
    watcher
}

fn is_named(invalidation: Invalidation, expected: &[&[u8]]) -> bool {
    invalidation == Invalidation::Paths(expected.iter().map(|path| path.to_vec()).collect())
}

#[test]
fn clean_watches_still_require_periodic_audits() {
    let root = tempfile::tempdir().unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let mut watcher = watcher(&directory);
    watcher.begin_scan();
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);
    assert!(!watcher.is_dirty().unwrap());
    watcher.last_scan = Instant::now() - Duration::from_secs(31);
    assert!(watcher.is_dirty().unwrap());
}

#[test]
fn events_name_their_paths_until_the_audit_is_due() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("nested")).unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let nested: OwnedFd = std::fs::File::open(root.path().join("nested"))
        .unwrap()
        .into();
    let mut watcher = watcher(&directory);
    assert_eq!(watcher.begin_scan(), Invalidation::All);
    watcher.directory(b"", &directory);
    watcher.directory(b"nested", &nested);
    watcher.finish_scan(false);

    std::fs::write(root.path().join("nested/file"), b"data").unwrap();
    std::fs::create_dir(root.path().join("new")).unwrap();
    assert!(watcher.is_dirty().unwrap());
    assert!(is_named(watcher.begin_scan(), &[b"nested/file", b"new"]));
    watcher.directory(b"", &directory);
    watcher.directory(b"nested", &nested);
    watcher.finish_scan(false);
    assert!(!watcher.is_dirty().unwrap());

    std::fs::write(root.path().join("nested/file"), b"more").unwrap();
    watcher.last_scan = Instant::now() - Duration::from_secs(31);
    assert_eq!(watcher.begin_scan(), Invalidation::All);
}

#[test]
fn a_deleted_directory_or_an_overflowing_burst_drops_every_digest() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("nested")).unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let nested: OwnedFd = std::fs::File::open(root.path().join("nested"))
        .unwrap()
        .into();
    let mut watcher = watcher(&directory);
    watcher.begin_scan();
    watcher.directory(b"", &directory);
    watcher.directory(b"nested", &nested);
    watcher.finish_scan(false);
    // An open descriptor defers IN_DELETE_SELF until it closes; the watcher keeps none open.
    drop(nested);
    std::fs::remove_dir(root.path().join("nested")).unwrap();
    assert!(watcher.is_dirty().unwrap());
    assert_eq!(watcher.begin_scan(), Invalidation::All);
    watcher.directory(b"", &directory);
    watcher.finish_scan(false);

    for index in 0..=MAX_PENDING_PATHS {
        std::fs::write(root.path().join(format!("file-{index}")), b"").unwrap();
    }
    assert_eq!(watcher.begin_scan(), Invalidation::All);
}

#[test]
fn a_moved_directory_keeps_the_watch_it_shares_with_its_old_path() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("nested")).unwrap();
    let directory: OwnedFd = std::fs::File::open(root.path()).unwrap().into();
    let nested: OwnedFd = std::fs::File::open(root.path().join("nested"))
        .unwrap()
        .into();
    let mut watcher = watcher(&directory);
    watcher.begin_scan();
    watcher.directory(b"", &directory);
    watcher.directory(b"nested", &nested);
    watcher.finish_scan(false);

    std::fs::rename(root.path().join("nested"), root.path().join("moved")).unwrap();
    assert_eq!(watcher.begin_scan(), Invalidation::All);
    watcher.directory(b"", &directory);
    watcher.directory(b"moved", &nested);
    watcher.finish_scan(false);
    assert!(!watcher.is_dirty().unwrap());

    std::fs::write(root.path().join("moved/file"), b"data").unwrap();
    assert!(watcher.is_dirty().unwrap());
    assert!(is_named(watcher.begin_scan(), &[b"moved/file"]));
}

mod content;
