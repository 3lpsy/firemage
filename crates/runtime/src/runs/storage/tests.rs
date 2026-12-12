#![allow(unsafe_code)]
use super::measure;
use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
};

#[test]
fn sparse_capacity_is_not_allocation_and_unrelated_files_are_ignored() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("disk.ext4");
    let mut file = File::create(&path).unwrap();
    file.set_len(8 * 1024 * 1024 * 1024).unwrap();
    file.seek(SeekFrom::Start(1024 * 1024)).unwrap();
    file.write_all(&[1; 4096]).unwrap();
    file.sync_all().unwrap();
    std::fs::write(directory.path().join("serial.log"), [2; 8192]).unwrap();
    let usage = measure(directory.path()).unwrap();
    assert_eq!(usage.capacity_bytes, 8 * 1024 * 1024 * 1024);
    assert_eq!(
        usage.allocated_bytes,
        file.metadata().unwrap().blocks() * 512
    );
    assert!(usage.allocated_bytes < usage.capacity_bytes);
    assert_eq!(usage.used_bytes.is_some(), usage.shared_bytes.is_some());
    if let (Some(used), Some(shared)) = (usage.used_bytes, usage.shared_bytes) {
        assert_eq!(used + shared, usage.allocated_bytes);
    }
}

#[test]
fn missing_disks_and_symlinks_are_unknown_instead_of_zero() {
    let directory = tempfile::tempdir().unwrap();
    assert!(measure(directory.path()).is_none());
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), directory.path().join("disk.ext4")).unwrap();
    assert!(measure(directory.path()).is_none());
}

#[test]
fn reflink_sharing_changes_when_other_reference_is_deleted() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("base");
    let mut source = File::create(&base).unwrap();
    source.write_all(&vec![7; 1024 * 1024]).unwrap();
    source.sync_all().unwrap();
    drop(source);
    let source = File::open(&base).unwrap();
    let run = directory.path().join("run");
    std::fs::create_dir(&run).unwrap();
    let target = File::create(run.join("disk.ext4")).unwrap();
    if unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE as _, source.as_raw_fd()) } != 0 {
        eprintln!("reflink allocation test requires a supporting host filesystem");
        return;
    }
    target.sync_all().unwrap();
    let before = measure(&run).unwrap();
    // A layered host filesystem may support cloning without exposing reliable sharing metrics.
    if let Some(shared) = before.shared_bytes {
        assert!(
            shared >= 1024 * 1024,
            "fresh clone must share source blocks"
        );
        drop(source);
        std::fs::remove_file(base).unwrap();
        let after = measure(&run).unwrap();
        assert_eq!(after.shared_bytes, Some(0));
        assert_eq!(after.used_bytes, Some(after.allocated_bytes));
    }
}
