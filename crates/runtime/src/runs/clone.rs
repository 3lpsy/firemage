#![allow(unsafe_code)]
use std::{
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::FileExt, unix::fs::OpenOptionsExt},
    path::Path,
};

/// Clones `base` into a new 0600 `dest` of the same length. A whole-file reflink is tried
/// first (btrfs, XFS); elsewhere only the allocated extents are copied and zero blocks inside
/// them are skipped, so sparse images stay sparse. Callers hold the VM lock.
pub(crate) fn clone_disk(base: &Path, dest: &Path) -> io::Result<()> {
    let source = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(base)?;
    let metadata = source.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "base disk must be a regular file",
        ));
    }
    let target = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    let length = metadata.len();
    if unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE as _, source.as_raw_fd()) } != 0 {
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut offset = 0u64;
        while offset < length {
            let Some(data) = seek(&source, offset, libc::SEEK_DATA)? else {
                break;
            };
            let hole = seek(&source, data, libc::SEEK_HOLE)?.unwrap_or(length);
            copy_range(&source, &target, data, hole, &mut buffer)?;
            offset = hole;
        }
    }
    target.set_len(length)?;
    target.sync_all()?;
    Ok(())
}

/// Copies `[start, end)` block by block, leaving all-zero 4 KiB blocks as holes.
fn copy_range(
    source: &File,
    target: &File,
    start: u64,
    end: u64,
    buffer: &mut [u8],
) -> io::Result<()> {
    let mut offset = start;
    while offset < end {
        let want = buffer.len().min((end - offset) as usize);
        let read = source.read_at(&mut buffer[..want], offset)?;
        if read == 0 {
            break;
        }
        for (index, block) in buffer[..read].chunks(4096).enumerate() {
            if block.iter().any(|byte| *byte != 0) {
                target.write_all_at(block, offset + (index * 4096) as u64)?;
            }
        }
        offset += read as u64;
    }
    Ok(())
}

/// `lseek` with SEEK_DATA/SEEK_HOLE; `None` once no more data follows `offset`.
fn seek(file: &File, offset: u64, whence: i32) -> io::Result<Option<u64>> {
    let result = unsafe { libc::lseek(file.as_raw_fd(), offset as libc::off_t, whence) };
    if result >= 0 {
        return Ok(Some(result as u64));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENXIO) {
        Ok(None)
    } else {
        Err(error)
    }
}
