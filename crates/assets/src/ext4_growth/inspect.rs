#![allow(unsafe_code)]
use anyhow::Context;
use std::{
    fs::{File, OpenOptions},
    os::fd::AsRawFd,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) fn marker_path(path: &Path) -> PathBuf {
    path.with_extension("ext4-resize")
}

pub(super) fn lock_marker(file: File) -> anyhow::Result<File> {
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "root resize marker must be a regular file"
    );
    firemage_errors::ensure_state!(
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
        "root resize is still in progress: {}",
        std::io::Error::last_os_error()
    );
    Ok(file)
}

/// Hold this guard while replacing a disk, so an orphaned resize tool cannot touch its successor.
pub fn lock_ext4_resize(path: &Path) -> anyhow::Result<Option<File>> {
    match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(marker_path(path))
    {
        Ok(file) => lock_marker(file).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn open_disk(path: &Path, writable: bool) -> anyhow::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(writable)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "root disk must be a regular file"
    );
    Ok(file)
}

pub(super) fn target_bytes(size_mib: u64) -> anyhow::Result<u64> {
    firemage_errors::ensure_valid!(
        (16..=firemage_wire::MAX_OCI_DISK_MIB).contains(&size_mib),
        "OCI disk size must be 16-65536 MiB"
    );
    Ok(size_mib * 1024 * 1024)
}

// Reject references to other devices before e2fsck can resolve them on the host.
// e2fsck verifies the remaining filesystem integrity before and after any resize.
// Field offsets: https://docs.kernel.org/filesystems/ext4/super.html
pub(super) fn filesystem_bytes(file: &File) -> anyhow::Result<u64> {
    let mut block = [0; 1024];
    file.read_exact_at(&mut block, 1024)?;
    anyhow::ensure!(block[0x38..0x3a] == [0x53, 0xef], "root disk is not ext4");
    let word = |offset: usize| {
        block
            .get(offset..)
            .and_then(|tail| tail.first_chunk::<4>())
            .copied()
            .map(u32::from_le_bytes)
            .context("truncated ext4 superblock")
    };
    anyhow::ensure!(
        word(0x60)? & 0x8 == 0
            && block[0xd0..0xe0].iter().all(|byte| *byte == 0)
            && word(0xe4)? == 0,
        "root disk must be self-contained; external ext4 journals are not supported"
    );
    let exponent = word(0x18)?;
    anyhow::ensure!(exponent <= 6, "invalid ext4 block size");
    let mut blocks = u64::from(word(0x4)?);
    if word(0x60)? & 0x80 != 0 {
        blocks |= u64::from(word(0x150)?) << 32;
    }
    anyhow::ensure!(blocks > 0, "invalid ext4 block count");
    blocks
        .checked_mul(1024 << exponent)
        .context("ext4 size overflow")
}

/// Checks both the image length and ext4 geometry, including interrupted growth.
/// Callers must keep exclusive access to the disk until growth or boot completes.
pub fn is_ext4_growth_required(path: &Path, size_mib: u64) -> anyhow::Result<bool> {
    let target = target_bytes(size_mib)?;
    let file = open_disk(path, false)?;
    let length = file.metadata()?.len();
    let filesystem = filesystem_bytes(&file)?;
    anyhow::ensure!(
        filesystem <= length,
        "ext4 filesystem exceeds its root disk"
    );
    firemage_errors::ensure_valid!(length <= target, "root disk cannot shrink");
    let pending = match std::fs::symlink_metadata(marker_path(path)) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.is_file(),
                "root resize marker must be a regular file"
            );
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    Ok(pending || length < target || filesystem < target)
}
