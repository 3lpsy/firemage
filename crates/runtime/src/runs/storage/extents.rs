use std::{fs::File, os::fd::AsRawFd};

const LAST: u32 = 0x1;
const UNWRITTEN: u32 = 0x800;
const SHARED: u32 = 0x2000;
const BATCH: usize = 64;
// Linux _IOWR('f', 11, struct fiemap), with the 32-byte header from linux/fiemap.h.
const FS_IOC_FIEMAP: libc::c_ulong = 0xc020660b;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Extent {
    logical: u64,
    physical: u64,
    length: u64,
    reserved64: [u64; 2],
    flags: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct Map {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    reserved: u32,
    extents: [Extent; BATCH],
}

/// Bounds work on fragmented files and never forces a sync of a running guest's disk.
pub(super) fn shared_bytes(file: &File, allocated: u64) -> Option<u64> {
    scan(allocated, |map| {
        // Map's C layout contains the header and the exact capacity passed to the kernel.
        unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_FIEMAP, map) == 0 }
    })
}

fn scan(allocated: u64, mut query: impl FnMut(&mut Map) -> bool) -> Option<u64> {
    let mut start = 0;
    let mut shared = 0u64;
    for _ in 0..64 {
        let mut map = Map {
            start,
            length: u64::MAX - start,
            flags: 0,
            mapped: 0,
            count: BATCH as u32,
            reserved: 0,
            extents: [Extent::default(); BATCH],
        };
        if !query(&mut map) || map.mapped as usize > BATCH {
            return None;
        }
        if map.mapped == 0 {
            return (shared <= allocated).then_some(shared);
        }
        for extent in &map.extents[..map.mapped as usize] {
            // Encoded, inline, delayed or unknown extents cannot be counted as physical bytes.
            if extent.flags & !(LAST | UNWRITTEN | SHARED) != 0
                || extent.length == 0
                || extent.logical < start
            {
                return None;
            }
            start = extent.logical.checked_add(extent.length)?;
            if extent.flags & SHARED != 0 {
                shared = shared.checked_add(extent.length)?;
            }
            if extent.flags & LAST != 0 {
                return (shared <= allocated).then_some(shared);
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "tests/extents_tests.rs"]
mod tests;
