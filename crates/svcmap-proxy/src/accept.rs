use nix::errno::Errno;
use std::{io, time::Duration};

/// How long to wait before the next `accept` after `error`, or `None` when the listening
/// socket itself is unusable. Running out of descriptors or memory waits for some to free up.
pub(crate) fn retry_delay(error: &io::Error) -> Option<Duration> {
    match error.raw_os_error().map(Errno::from_raw) {
        Some(Errno::EBADF | Errno::EINVAL | Errno::ENOTSOCK | Errno::EFAULT) => None,
        Some(
            Errno::ECONNABORTED | Errno::ECONNRESET | Errno::EINTR | Errno::EAGAIN | Errno::EPROTO,
        ) => Some(Duration::ZERO),
        _ => Some(Duration::from_millis(100)),
    }
}
