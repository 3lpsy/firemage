#![allow(unsafe_code)]
use crate::error::Outcome;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The value of one xattr without following links, or `None` when it is absent.
pub fn read(path: &Path, name: &str) -> Outcome<Option<Vec<u8>>> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    let name = CString::new(name).map_err(std::io::Error::other)?;
    let mut buffer = vec![0u8; 65536];
    // SAFETY: valid C strings and a writable buffer of the given length.
    let length = unsafe {
        libc::lgetxattr(
            path.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    if length < 0 {
        let error = std::io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENODATA) | Some(libc::ENOTSUP) => Ok(None),
            _ => Err(error.into()),
        };
    }
    buffer.truncate(length as usize);
    Ok(Some(buffer))
}
