#![allow(unsafe_code)]
use std::os::fd::{AsRawFd, OwnedFd};

pub(super) struct Transport(pub OwnedFd);
impl Drop for Transport {
    fn drop(&mut self) {
        unsafe {
            libc::shutdown(self.0.as_raw_fd(), libc::SHUT_RDWR);
        }
    }
}
