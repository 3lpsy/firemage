use std::os::unix::fs::{MetadataExt, PermissionsExt};

/// Needs e2fsprogs; skipped where `mkfs.ext4` is unavailable.
#[tokio::test]
async fn volumes_are_sparse_private_and_labeled() {
    if std::process::Command::new("mkfs.ext4")
        .arg("-V")
        .output()
        .is_err()
    {
        eprintln!("skipping: e2fsprogs unavailable");
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("volume-cache.ext4");
    super::volume(&path, 256, "cache").await.unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    assert_eq!(metadata.len(), 256 * 1024 * 1024);
    assert!(
        metadata.blocks() * 512 < metadata.len() / 4,
        "volume is not sparse"
    );
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    let bytes = std::fs::read(&path).unwrap();
    let superblock = &bytes[1024..2048];
    assert_eq!(&superblock[0x38..0x3a], &[0x53, 0xef]);
    assert_eq!(&superblock[0x78..0x88], b"cache\0\0\0\0\0\0\0\0\0\0\0");
    assert!(!path.with_extension("partial").exists());
    assert!(
        super::volume(&path, 64, "a-label-over-16-bytes")
            .await
            .is_err()
    );
}
