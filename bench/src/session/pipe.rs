#![allow(unsafe_code)]
use crate::error::{Failure, Outcome};
use crate::jsonio::json_line;
use serde_json::{Map, Value};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::ChildStdout;
use std::time::{Duration, Instant};

const MAX_LINE: usize = 4 * 1024 * 1024;

/// The probe's stdout, read one bounded JSON line at a time with a deadline.
pub struct Lines {
    stdout: ChildStdout,
    buffer: Vec<u8>,
}

impl Lines {
    pub fn new(stdout: ChildStdout) -> Self {
        Self {
            stdout,
            buffer: Vec::new(),
        }
    }

    pub fn next(&mut self, timeout: Duration) -> Outcome<Map<String, Value>> {
        let deadline = Instant::now() + timeout;
        let end = loop {
            if let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                break end + 1;
            }
            // A stop signal or expired case ends a blocking read, as the alarm interrupted it.
            crate::control::ensure_running()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Failure::timeout("probe response deadline exceeded"));
            }
            if !readable(
                self.stdout.as_raw_fd(),
                remaining.min(Duration::from_secs(1)),
            )? {
                continue;
            }
            let mut block = vec![0; 65536];
            let read = self.stdout.read(&mut block)?;
            if read == 0 {
                return Err(Failure::failed("probe exited without response"));
            }
            self.buffer.extend_from_slice(&block[..read]);
            if self.buffer.len() > MAX_LINE {
                return Err(Failure::failed("probe JSON line exceeds 4 MiB"));
            }
        };
        let line: Vec<u8> = self.buffer.drain(..end).collect();
        json_line(&line, MAX_LINE)
    }
}

/// Waits for input on `fd` for at most `timeout`.
pub fn readable(fd: i32, timeout: Duration) -> Outcome<bool> {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let result = unsafe {
        libc::poll(
            &mut poll,
            1,
            timeout.as_millis().min(i32::MAX as u128) as i32,
        )
    };
    if result < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error.into());
    }
    Ok(result > 0)
}
