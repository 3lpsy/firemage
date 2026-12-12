#![allow(unsafe_code)]
use super::user::GuestUser;
use std::{ffi::CString, fs::File, io, os::fd::AsRawFd};

/// Everything the privilege drop needs, built before `spawn` so `pre_exec` never allocates.
pub struct Credentials {
    uid: libc::uid_t,
    gid: libc::gid_t,
    groups: Vec<libc::gid_t>,
    home: CString,
}

impl Credentials {
    pub fn new(user: &GuestUser) -> io::Result<Self> {
        Ok(Self {
            uid: user.uid,
            gid: user.gid,
            groups: user.groups.clone(),
            home: CString::new(user.home.as_str())
                .map_err(|_| io::Error::other("guest user home contains NUL"))?,
        })
    }

    /// Runs in `pre_exec` after `setsid`/`TIOCSCTTY` and before `PR_SET_PDEATHSIG`, which a uid
    /// change would clear. Only async-signal-safe calls.
    pub unsafe fn apply(&self) -> io::Result<()> {
        unsafe {
            if libc::setgroups(self.groups.len(), self.groups.as_ptr()) < 0
                || libc::setgid(self.gid) < 0
                || libc::setuid(self.uid) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getuid() != self.uid
                || libc::geteuid() != self.uid
                || libc::getgid() != self.gid
                || libc::getegid() != self.gid
            {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
            if libc::chdir(self.home.as_ptr()) < 0 && libc::chdir(c"/".as_ptr()) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

/// Gives the user its terminal: group `tty` and 0620 when that group exists, otherwise 0600.
pub fn own_terminal(slave: &File, user: &GuestUser) -> io::Result<()> {
    let (gid, mode) = user
        .tty_gid
        .map_or((libc::gid_t::MAX, 0o600), |gid| (gid, 0o620));
    let fd = slave.as_raw_fd();
    if unsafe { libc::fchown(fd, user.uid, gid) } < 0 || unsafe { libc::fchmod(fd, mode) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
