use crate::{FilesystemEndpoint, sys};
use std::io;
use std::os::fd::AsRawFd;

const NAME: &std::ffi::CStr = c"user.firemage.mount-identity";

impl FilesystemEndpoint {
    /// Pins a persistent root identity and rejects filesystems lacking safe staging markers.
    pub fn with_root_identity(self) -> io::Result<Self> {
        self.with_root_identity_using(create)
    }

    fn with_root_identity_using(
        mut self,
        create: impl FnOnce(i32, &str) -> io::Result<()>,
    ) -> io::Result<Self> {
        let fd = self.root.as_raw_fd();
        self.identity = match read(fd)? {
            Some(identity) => Some(identity),
            None => {
                let mut bytes = [0u8; 16];
                if unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) } != 16 {
                    return Err(io::Error::last_os_error());
                }
                let created = hex::encode(bytes);
                match create(fd, &created) {
                    Ok(()) => {
                        sys::sync(fd)?;
                        Some(created)
                    }
                    Err(error) if error.raw_os_error() == Some(libc::EEXIST) => read(fd)?,
                    Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => {
                        return Err(crate::staging::unsupported_filesystem());
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        Ok(self)
    }
}

fn create(fd: i32, identity: &str) -> io::Result<()> {
    let result = unsafe {
        libc::fsetxattr(
            fd,
            NAME.as_ptr(),
            identity.as_ptr().cast(),
            identity.len(),
            libc::XATTR_CREATE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn read(fd: i32) -> io::Result<Option<String>> {
    let mut value = [0u8; 64];
    let size =
        unsafe { libc::fgetxattr(fd, NAME.as_ptr(), value.as_mut_ptr().cast(), value.len()) };
    if size < 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENODATA | libc::ENOTSUP) => Ok(None),
            _ => Err(error),
        };
    }
    let identity = std::str::from_utf8(&value[..size as usize])
        .ok()
        .filter(|identity| firemage_mount_types::is_tree_identity(identity))
        .ok_or_else(|| io::Error::other("invalid mount identity attribute"))?;
    Ok(Some(identity.to_owned()))
}

#[cfg(test)]
#[path = "tests/identity_tests.rs"]
mod tests;
