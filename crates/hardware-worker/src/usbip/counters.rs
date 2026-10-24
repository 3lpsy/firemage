use std::{
    fs::File,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::NonNull,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, ensure};

use super::model::RawUsbCounters;

const SIZE: usize = 8 * size_of::<AtomicU64>();
const SEALS: i32 = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW;

struct Mapping(NonNull<[AtomicU64; 8]>);

// The immutable mapping contains only aligned atomics; worker-controlled values never describe memory.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn open(fd: OwnedFd, writable: bool) -> Result<Self> {
        let file = File::from(fd);
        let metadata = file.metadata()?;
        let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
        ensure!(
            metadata.is_file()
                && metadata.len() == SIZE as u64
                && seals >= 0
                && seals & SEALS == SEALS,
            "invalid raw USB counter memory"
        );
        let protection = libc::PROT_READ | if writable { libc::PROT_WRITE } else { 0 };
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SIZE,
                protection,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        ensure!(address != libc::MAP_FAILED, "cannot map raw USB counters");
        Ok(Self(
            NonNull::new(address.cast()).context("null raw USB counter mapping")?,
        ))
    }

    fn fields(&self) -> &[AtomicU64; 8] {
        // Size seals keep this fixed mapping valid even after the child or its descriptors are gone.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0.as_ptr().cast(), SIZE) };
    }
}

pub(super) struct CounterReader(Mapping);
pub(super) struct CounterWriter(Mapping);

impl CounterReader {
    pub fn create() -> Result<(Self, OwnedFd)> {
        let fd = unsafe {
            libc::memfd_create(
                c"raw-usb-counters".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        ensure!(fd >= 0, "cannot create raw USB counters");
        let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        file.set_len(SIZE as u64)?;
        ensure!(
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, SEALS) } == 0,
            "cannot seal raw USB counter size"
        );
        let reader = Self(Mapping::open(file.try_clone()?.into(), false)?);
        Ok((reader, file.into()))
    }

    pub fn snapshot(&self) -> RawUsbCounters {
        let values = self
            .0
            .fields()
            .each_ref()
            .map(|value| value.load(Ordering::Acquire));
        RawUsbCounters {
            bytes_to_host: values[0],
            bytes_to_guest: values[1],
            guest_frames: values[2],
            host_frames: values[3],
            submitted_transfers: values[4],
            completed_transfers: values[5],
            transfer_errors: values[6],
            errors: values[7],
        }
    }
}

impl CounterWriter {
    pub fn open(fd: OwnedFd) -> Result<Self> {
        Ok(Self(Mapping::open(fd, true)?))
    }

    pub fn publish(&self, counters: &RawUsbCounters) {
        let values = [
            counters.bytes_to_host,
            counters.bytes_to_guest,
            counters.guest_frames,
            counters.host_frames,
            counters.submitted_transfers,
            counters.completed_transfers,
            counters.transfer_errors,
            counters.errors,
        ];
        for (field, value) in self.0.fields().iter().zip(values) {
            field.store(value, Ordering::Release);
        }
    }
}

#[cfg(test)]
#[path = "tests/counters_tests.rs"]
mod tests;
