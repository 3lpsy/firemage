#![allow(unsafe_code)]
use firemage_wire::RunDiskUsage;
use std::{
    collections::HashSet,
    fs::File,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

/// Reads host allocation only; guest filesystems are never opened or mounted.
pub(crate) fn measure(directory: &Path) -> Option<RunDiskUsage> {
    let mut result = RunDiskUsage {
        capacity_bytes: 0,
        allocated_bytes: 0,
        used_bytes: Some(0),
        shared_bytes: Some(0),
    };
    let mut identities = HashSet::new();
    let mut count = 0;
    for entry in std::fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_str()?;
        if name != "disk.ext4" && !(name.starts_with("drive-") && name.ends_with(".img")) {
            continue;
        }
        count += 1;
        if count > 128 {
            return None;
        }
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        if !identities.insert((metadata.dev(), metadata.ino())) {
            continue;
        }
        let allocated = metadata.blocks().checked_mul(512)?;
        result.capacity_bytes = result.capacity_bytes.checked_add(metadata.len())?;
        result.allocated_bytes = result.allocated_bytes.checked_add(allocated)?;
        let shared = shared_bytes(&file, allocated);
        result.shared_bytes = result
            .shared_bytes
            .zip(shared)
            .and_then(|(a, b)| a.checked_add(b));
        result.used_bytes = result
            .shared_bytes
            .and_then(|shared| result.allocated_bytes.checked_sub(shared));
    }
    (count > 0).then_some(result)
}

fn shared_bytes(file: &File, allocated: u64) -> Option<u64> {
    let mut filesystem = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // fstatfs initializes the structure on success; only known sharing semantics are reported.
    if unsafe { libc::fstatfs(file.as_raw_fd(), filesystem.as_mut_ptr()) } != 0 {
        return None;
    }
    match unsafe { filesystem.assume_init() }.f_type as u64 {
        0xef53 => Some(0), // ext2/3/4 do not share file data through reflinks.
        0x58465342 | 0x9123683e => super::extents::shared_bytes(file, allocated), // XFS, Btrfs
        _ => None,
    }
}
