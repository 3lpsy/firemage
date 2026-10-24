use super::*;
use crate::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Limits, Permissions};

#[path = "multi_staging_tests.rs"]
mod multi;

#[test]
fn surviving_staging_reclamation_preserves_files_published_through_one_slot() {
    use std::os::unix::fs::MetadataExt;

    for remaining in ["empty", "alias", "partial"] {
        let root = tempfile::tempdir().unwrap();
        let parent = std::fs::File::open(root.path()).unwrap();
        let stage = Staging::create(parent.as_raw_fd()).unwrap();
        let directory = root.path().join(stage.name.to_str().unwrap());
        let staged = directory.join("entry");
        std::fs::write(&staged, b"installed content").unwrap();
        std::fs::File::open(&staged).unwrap().sync_all().unwrap();
        stage
            .commit(
                &CString::new("destination").unwrap(),
                libc::RENAME_NOREPLACE,
            )
            .unwrap();
        let destination = root.path().join("destination");
        let before = std::fs::metadata(&destination).unwrap();
        std::fs::write(&staged, b"second content").unwrap();
        std::fs::File::open(&staged).unwrap().sync_all().unwrap();
        stage
            .publish(&CString::new("second").unwrap(), libc::RENAME_NOREPLACE)
            .unwrap();
        let second = root.path().join("second");
        let second_before = std::fs::metadata(&second).unwrap();
        match remaining {
            "alias" => std::fs::hard_link(&destination, &staged).unwrap(),
            "partial" => std::fs::write(&staged, b"partial third content").unwrap(),
            _ => {}
        }
        let dir = stage.directory.as_raw_fd();
        let parent_fd = stage.parent.as_raw_fd();
        std::mem::forget(stage);
        unsafe {
            libc::close(dir);
            libc::close(parent_fd);
        }

        let mut endpoint =
            FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default())
                .unwrap();
        assert_eq!(endpoint.scan().unwrap().len(), 2);
        assert!(endpoint.deferred_paths().is_empty());
        assert!(!directory.exists());
        let after = std::fs::metadata(&destination).unwrap();
        assert_eq!((after.dev(), after.ino()), (before.dev(), before.ino()));
        assert_eq!(after.nlink(), 1);
        assert_eq!(std::fs::read(&destination).unwrap(), b"installed content");
        let second_after = std::fs::metadata(&second).unwrap();
        assert_eq!(
            (second_after.dev(), second_after.ino()),
            (second_before.dev(), second_before.ino())
        );
        assert_eq!(second_after.nlink(), 1);
        assert_eq!(std::fs::read(&second).unwrap(), b"second content");
    }
}

#[test]
fn no_replace_commit_preserves_a_competing_destination() {
    use std::os::unix::fs::MetadataExt;

    let root = tempfile::tempdir().unwrap();
    let parent = std::fs::File::open(root.path()).unwrap();
    let stage = Staging::create(parent.as_raw_fd()).unwrap();
    let directory = root.path().join(stage.name.to_str().unwrap());
    let staged = directory.join("entry");
    std::fs::write(&staged, b"staged content").unwrap();
    let destination = root.path().join("destination");
    std::fs::write(&destination, b"competing content").unwrap();
    let before = std::fs::metadata(&destination).unwrap();

    let error = stage
        .commit(
            &CString::new("destination").unwrap(),
            libc::RENAME_NOREPLACE,
        )
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EEXIST));
    let after = std::fs::metadata(&destination).unwrap();
    assert_eq!((after.dev(), after.ino()), (before.dev(), before.ino()));
    assert_eq!(std::fs::read(&destination).unwrap(), b"competing content");
    assert_eq!(std::fs::read(&staged).unwrap(), b"staged content");
    drop(stage);
    assert!(!directory.exists());
    assert_eq!(std::fs::read(&destination).unwrap(), b"competing content");
}

#[test]
fn interrupted_transfer_is_reclaimed_without_touching_unmarked_user_files() {
    let root = tempfile::tempdir().unwrap();
    let parent = std::fs::File::open(root.path()).unwrap();
    let stage = Staging::create(parent.as_raw_fd()).unwrap();
    let directory = root.path().join(stage.name.to_str().unwrap());
    std::fs::write(directory.join("entry"), b"partial content").unwrap();
    let dir = stage.directory.as_raw_fd();
    let parent_fd = stage.parent.as_raw_fd();
    std::mem::forget(stage);
    unsafe {
        libc::close(dir);
        libc::close(parent_fd);
    }
    let preserved = root.path().join(".firemage-stage-user");
    std::fs::create_dir(&preserved).unwrap();
    std::fs::write(preserved.join("entry"), b"user data").unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    assert!(endpoint.scan().unwrap().is_empty());
    assert!(endpoint.deferred_paths().is_empty());
    assert!(!directory.exists());
    assert_eq!(
        std::fs::read(preserved.join("entry")).unwrap(),
        b"user data"
    );
}
#[test]
fn crafted_staging_cannot_unlink_an_outside_hardlink() {
    use std::os::unix::fs::MetadataExt;
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let outside = parent.path().join("outside");
    std::fs::write(&outside, b"secret").unwrap();
    let dir = std::fs::File::open(&root).unwrap();
    let stage = Staging::create(dir.as_raw_fd()).unwrap();
    let staged = root.join(stage.name.to_str().unwrap()).join("entry");
    std::fs::hard_link(&outside, &staged).unwrap();
    let before = std::fs::metadata(&outside).unwrap();
    assert!(reclaim(dir.as_raw_fd(), dir.as_raw_fd(), stage.name.as_bytes(), 100).is_err());
    assert!(staged.exists());
    assert_eq!(std::fs::metadata(&outside).unwrap().nlink(), before.nlink());
    std::fs::remove_file(staged).unwrap();
}

#[test]
fn reclamation_reports_only_removed_owned_staging_directories() {
    let root = tempfile::tempdir().unwrap();
    let directory = std::fs::File::open(root.path()).unwrap();
    let fd = directory.as_raw_fd();
    for name in ["ordinary", ".firemage-stage-file"] {
        std::fs::write(root.path().join(name), b"user data").unwrap();
        assert!(!reclaim(fd, fd, name.as_bytes(), 100).unwrap());
        assert_eq!(std::fs::read(root.path().join(name)).unwrap(), b"user data");
    }
    std::fs::create_dir(root.path().join(".firemage-stage-unmarked")).unwrap();
    assert!(!reclaim(fd, fd, b".firemage-stage-unmarked", 100).unwrap());
    assert!(root.path().join(".firemage-stage-unmarked").is_dir());

    for has_entry in [false, true] {
        let stage = Staging::create(fd).unwrap();
        let path = root.path().join(stage.name.to_str().unwrap());
        std::fs::write(path.join("extra"), b"user data").unwrap();
        assert!(!reclaim(fd, fd, stage.name.as_bytes(), 100).unwrap());
        assert_eq!(std::fs::read(path.join("extra")).unwrap(), b"user data");
        std::fs::remove_file(path.join("extra")).unwrap();
        if has_entry {
            std::fs::write(path.join("entry"), b"partial").unwrap();
        }
        assert!(reclaim(fd, fd, stage.name.as_bytes(), 100).unwrap());
        assert!(!path.exists());
    }
}
