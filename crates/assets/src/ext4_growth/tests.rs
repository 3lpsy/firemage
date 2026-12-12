#![allow(unsafe_code)]
use super::{grow_ext4, inspect::*, is_ext4_growth_required};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};

#[tokio::test]
async fn external_journal_metadata_is_rejected_before_resize_mutations() {
    // Synthetic superblocks exercise rejection without passing foreign-device metadata to tools.
    for (offset, value) in [
        (0x60, 0x8u32),
        (0xd0, u32::MAX),
        (0xdc, u32::MAX),
        (0xe4, u32::MAX),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("rootfs.ext4");
        let disk = std::fs::File::create(&path).unwrap();
        disk.set_len(32 * 1024 * 1024).unwrap();
        let mut block = [0u8; 1024];
        block[0x38..0x3a].copy_from_slice(&[0x53, 0xef]);
        block[0x4..0x8].copy_from_slice(&32768u32.to_le_bytes());
        block[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        disk.write_all_at(&block, 1024).unwrap();
        assert!(
            is_ext4_growth_required(&path, 64)
                .unwrap_err()
                .to_string()
                .contains("external ext4 journals")
        );
        assert!(
            grow_ext4(&path, 64)
                .await
                .unwrap_err()
                .to_string()
                .contains("external ext4 journals")
        );
        assert!(!marker_path(&path).exists());
        assert_eq!(disk.metadata().unwrap().len(), 32 * 1024 * 1024);
        let mut after = [0u8; 1024];
        open_disk(&path, false)
            .unwrap()
            .read_exact_at(&mut after, 1024)
            .unwrap();
        assert_eq!(after, block);
    }
}

async fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("kept"), b"guest data survives growth\n").unwrap();
    let disk = directory.path().join("rootfs.ext4");
    crate::ext4(&source, &disk, 32, "rootfs").await.unwrap();
    (directory, disk)
}

fn payload(disk: &std::path::Path) -> Vec<u8> {
    let output = std::process::Command::new("debugfs")
        .args(["-R", "cat /kept"])
        .arg(disk)
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

#[tokio::test]
async fn sparse_ext4_growth_preserves_contents_identity_and_is_idempotent() {
    let (_directory, disk) = fixture().await;
    let before = std::fs::metadata(&disk).unwrap();
    assert!(!is_ext4_growth_required(&disk, 32).unwrap());
    grow_ext4(&disk, 64).await.unwrap();
    let after = std::fs::metadata(&disk).unwrap();
    assert_eq!(after.ino(), before.ino());
    assert_eq!(after.permissions().mode(), before.permissions().mode());
    assert_eq!(after.len(), 64 * 1024 * 1024);
    assert!(after.blocks() * 512 < after.len() / 2, "disk is not sparse");
    assert_eq!(
        filesystem_bytes(&open_disk(&disk, false).unwrap()).unwrap(),
        after.len()
    );
    assert_eq!(payload(&disk), b"guest data survives growth\n");
    assert!(!marker_path(&disk).exists());
    grow_ext4(&disk, 64).await.unwrap();
    assert!(!is_ext4_growth_required(&disk, 64).unwrap());
    assert!(
        grow_ext4(&disk, 32)
            .await
            .unwrap_err()
            .to_string()
            .contains("shrink")
    );
    assert_eq!(std::fs::metadata(&disk).unwrap().len(), after.len());
    assert_eq!(payload(&disk), b"guest data survives growth\n");
}

#[tokio::test]
async fn interrupted_growth_retries_when_file_is_large_but_filesystem_is_small() {
    let (_directory, disk) = fixture().await;
    std::fs::write(marker_path(&disk), []).unwrap();
    open_disk(&disk, true)
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    assert!(is_ext4_growth_required(&disk, 64).unwrap());
    grow_ext4(&disk, 64).await.unwrap();
    assert!(!is_ext4_growth_required(&disk, 64).unwrap());
    assert_eq!(payload(&disk), b"guest data survives growth\n");

    // A crash after resize2fs still requires the post-resize check before removing the marker.
    std::fs::write(marker_path(&disk), []).unwrap();
    assert!(is_ext4_growth_required(&disk, 64).unwrap());
    grow_ext4(&disk, 64).await.unwrap();
    assert!(!marker_path(&disk).exists());
}

#[tokio::test]
async fn filesystem_check_failure_retains_marker_and_never_skips_retry() {
    let (_directory, disk) = fixture().await;
    let file = open_disk(&disk, true).unwrap();
    let mut flags = [0; 4];
    file.read_exact_at(&mut flags, 1024 + 0x60).unwrap();
    let unknown_feature = u32::from_le_bytes(flags) | 0x8000_0000;
    file.write_all_at(&unknown_feature.to_le_bytes(), 1024 + 0x60)
        .unwrap();
    // Simulate a failed operation after extension; length alone cannot prove success.
    file.set_len(64 * 1024 * 1024).unwrap();
    for _ in 0..2 {
        let error = grow_ext4(&disk, 64).await.unwrap_err();
        assert!(error.to_string().contains("e2fsck failed"), "{error:#}");
        assert!(marker_path(&disk).exists());
        assert!(is_ext4_growth_required(&disk, 64).unwrap());
        assert_eq!(filesystem_bytes(&file).unwrap(), 32 * 1024 * 1024);
    }
}

#[tokio::test]
async fn growth_rejects_symlinks_nonregular_files_and_invalid_sizes_before_writes() {
    let (directory, disk) = fixture().await;
    let linked = directory.path().join("link.ext4");
    std::os::unix::fs::symlink(&disk, &linked).unwrap();
    assert!(grow_ext4(&linked, 64).await.is_err());
    assert!(grow_ext4(directory.path(), 64).await.is_err());
    for size in [0, 15, 65537, u64::MAX] {
        assert!(grow_ext4(&disk, size).await.is_err());
    }
    std::os::unix::fs::symlink(directory.path().join("victim"), marker_path(&disk)).unwrap();
    assert!(grow_ext4(&disk, 64).await.is_err());
    assert!(!directory.path().join("victim").exists());
    assert_eq!(std::fs::metadata(&disk).unwrap().len(), 32 * 1024 * 1024);
}

#[tokio::test]
async fn an_existing_resize_writer_blocks_recovery_until_it_releases_the_marker() {
    let (_directory, disk) = fixture().await;
    let writer = std::fs::File::create(marker_path(&disk)).unwrap();
    assert_eq!(
        unsafe { libc::flock(writer.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let error = grow_ext4(&disk, 64).await.unwrap_err();
    assert!(
        error.to_string().contains("resize is still in progress"),
        "{error:#}"
    );
    assert_eq!(std::fs::metadata(&disk).unwrap().len(), 32 * 1024 * 1024);
    drop(writer);
    grow_ext4(&disk, 64).await.unwrap();
    assert_eq!(payload(&disk), b"guest data survives growth\n");
}
