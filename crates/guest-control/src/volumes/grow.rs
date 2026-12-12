#![allow(unsafe_code)]
use std::{fs, io, os::fd::AsRawFd, path::Path};

// `_IOR(0x12, 114, u64)` and `_IOW('f', 16, u64)` from linux/fs.h and ext4.h.
const BLKGETSIZE64: u32 = 0x8008_1272;
const EXT4_IOC_RESIZE_FS: u32 = 0x4008_6610;

/// Grows the ext4 filesystem mounted at `target` to fill `device`, which the host enlarged
/// while the VM was stopped. The kernel resizes a mounted filesystem in place.
pub(super) fn fill_device(device: &Path, target: &Path) -> io::Result<Option<u64>> {
    let bytes = device_bytes(device)?;
    let stat = usage(target)?;
    let Some(blocks) = grown_blocks(bytes, stat.block_size, stat.blocks) else {
        return Ok(None);
    };
    let directory = fs::File::open(target)?;
    let mut count = blocks;
    let result = unsafe { libc::ioctl(directory.as_raw_fd(), EXT4_IOC_RESIZE_FS as _, &mut count) };
    if result == 0 {
        Ok(Some(blocks))
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The block count that fills a `device_bytes` disk, when it adds at least one block.
pub(super) fn grown_blocks(device_bytes: u64, block_size: u64, blocks: u64) -> Option<u64> {
    let fitting = device_bytes.checked_div(block_size)?;
    (fitting > blocks).then_some(fitting)
}

fn device_bytes(device: &Path) -> io::Result<u64> {
    let file = fs::File::open(device)?;
    let mut bytes = 0u64;
    let result = unsafe { libc::ioctl(file.as_raw_fd(), BLKGETSIZE64 as _, &mut bytes) };
    if result == 0 {
        Ok(bytes)
    } else {
        Err(io::Error::last_os_error())
    }
}

struct Usage {
    block_size: u64,
    blocks: u64,
}

fn usage(target: &Path) -> io::Result<Usage> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(target.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    let result = unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    Ok(Usage {
        block_size: u64::try_from(stat.f_bsize).map_err(io::Error::other)?,
        blocks: stat.f_blocks,
    })
}
