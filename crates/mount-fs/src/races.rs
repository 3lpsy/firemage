use firemage_mount_sync::{EndpointErrorKind, changed, endpoint_error};
use std::io;

/// Only disappearance/type changes after observing a descendant are retryable.
pub(crate) fn observed(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(libc::ENOENT | libc::ENOTDIR) => {
            changed("observed mount entry disappeared or changed type")
        }
        _ if matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        ) =>
        {
            changed("observed mount entry disappeared or changed type")
        }
        _ => error,
    }
}

pub(crate) fn created(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::EEXIST) {
        changed("mount entry was created concurrently")
    } else {
        observed(error)
    }
}

pub(crate) fn removed(error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::ENOTEMPTY) {
        endpoint_error(
            EndpointErrorKind::DirectoryNotEmpty,
            "mount directory is not empty",
        )
    } else {
        observed(error)
    }
}
