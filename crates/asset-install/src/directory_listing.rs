#![allow(unsafe_code)]
use crate::directory::{Directory, check};
use anyhow::ensure;
use std::{ffi::CStr, io};

impl Directory {
    pub(crate) fn names(&self) -> anyhow::Result<Vec<Vec<u8>>> {
        let raw = check(unsafe {
            libc::openat(
                self.fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })?;
        let pointer = unsafe { libc::fdopendir(raw) };
        if pointer.is_null() {
            unsafe {
                libc::close(raw);
            }
            return Err(io::Error::last_os_error().into());
        }
        struct Listing(*mut libc::DIR);
        impl Drop for Listing {
            fn drop(&mut self) {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
        let listing = Listing(pointer);
        let mut names = Vec::new();
        loop {
            unsafe {
                *libc::__errno_location() = 0;
            }
            let entry = unsafe { libc::readdir(listing.0) };
            if entry.is_null() {
                let error = unsafe { *libc::__errno_location() };
                ensure!(
                    error == 0,
                    "cannot enumerate asset directory: {}",
                    io::Error::from_raw_os_error(error)
                );
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(name.to_vec());
            }
            ensure!(
                names.len() <= crate::MAX_ENTRIES,
                "asset directory exceeds entry limit"
            );
        }
        names.sort();
        Ok(names)
    }
}
