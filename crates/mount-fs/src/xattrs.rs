use crate::{FilesystemEndpoint, sys};
use std::collections::BTreeMap;
use std::io;
impl FilesystemEndpoint {
    pub(crate) fn read_xattrs(&self, fd: i32) -> io::Result<BTreeMap<String, Vec<u8>>> {
        let mut attributes = BTreeMap::new();
        let mut total = 0usize;
        for name in &self.permissions.xattrs {
            let key = sys::cstring(name.as_bytes())?;
            let size = unsafe { libc::fgetxattr(fd, key.as_ptr(), std::ptr::null_mut(), 0) };
            if size < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ENODATA) {
                    continue;
                }
                return Err(error);
            }
            total = total
                .checked_add(size as usize)
                .ok_or_else(|| io::Error::other("mount xattr size overflow"))?;
            if total > 8192 {
                return Err(io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    "mount extended attributes exceed limit",
                ));
            }
            let mut value = vec![0u8; size as usize];
            let read = unsafe {
                libc::fgetxattr(fd, key.as_ptr(), value.as_mut_ptr().cast(), value.len())
            };
            ensure_xattr_read(
                if read < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(read as usize)
                },
                size as usize,
            )?;
            attributes.insert(name.clone(), value);
        }
        Ok(attributes)
    }
    pub(crate) fn apply_xattrs(
        &self,
        fd: i32,
        attributes: &BTreeMap<String, Vec<u8>>,
    ) -> io::Result<()> {
        for (name, value) in attributes {
            if !self.permissions.xattrs.contains(name) {
                continue;
            }
            let name = sys::cstring(name.as_bytes())?;
            sys::cvt(unsafe {
                libc::fsetxattr(fd, name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
            })?;
        }
        for name in &self.permissions.xattrs {
            if attributes.contains_key(name) {
                continue;
            }
            let name = sys::cstring(name.as_bytes())?;
            if unsafe { libc::fremovexattr(fd, name.as_ptr()) } != 0
                && io::Error::last_os_error().raw_os_error() != Some(libc::ENODATA)
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

fn ensure_xattr_read(read: io::Result<usize>, expected: usize) -> io::Result<()> {
    match read {
        Ok(size) if size == expected => Ok(()),
        Ok(_) => Err(firemage_mount_sync::changed(
            "extended attribute changed during scan",
        )),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ERANGE | libc::ENODATA)) => Err(
            firemage_mount_sync::changed("extended attribute changed during scan"),
        ),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "tests/xattrs_tests.rs"]
mod tests;
