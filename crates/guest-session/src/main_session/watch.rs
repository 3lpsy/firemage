#![allow(unsafe_code)]
use super::fallback::Output;
use crate::session::pidfd_open;
use firemage_guest_protocol::SessionExit;
use std::{
    fs::File,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    process::Child,
};

// Waits for the child. If the link ends first, the helper is gone: drain the PTY from then on.
pub(super) fn watch(
    child: &mut Child,
    master: &mut File,
    link: &mut Option<UnixStream>,
    output: &mut Output,
) -> SessionExit {
    // Bounded polling also observes a caught termination when no output arrives.
    let exit_fd = pidfd_open(child.id());
    let timeout = 100;
    let mut is_closed = false;
    let mut forwarded = false;
    loop {
        let status = match child.try_wait() {
            Ok(status) => status,
            // Not expected; a blocking wait still ends with the child, `1` if even that fails.
            Err(_) => Some(
                child
                    .wait()
                    .unwrap_or(std::process::ExitStatus::from_raw(1 << 8)),
            ),
        };
        if let Some(status) = status {
            return SessionExit {
                code: status.code(),
                signal: status.signal(),
            };
        }
        if !forwarded && let Some(signal) = firemage_guest_workload::signals::requested() {
            // Managed shutdown already signaled its snapshot once; keep the PTY relay alive.
            if !firemage_guest_workload::ShutdownAdmission::is_shutdown() {
                unsafe {
                    libc::kill(-(child.id() as i32), signal);
                }
            }
            forwarded = true;
        }
        let fd = match link {
            Some(stream) => stream.as_raw_fd(),
            None if is_closed => -1,
            None => master.as_raw_fd(),
        };
        let pollfd = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let exit = exit_fd.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let mut poll = [pollfd(fd), pollfd(exit)];
        if unsafe { libc::poll(poll.as_mut_ptr(), 2, timeout) } <= 0 || poll[0].revents == 0 {
            continue;
        }
        if link.is_some() {
            // The helper never writes before the exit; readable means it is gone.
            *link = None;
            eprintln!("[firemage] guest helper ended; main process output goes to the console");
        } else {
            is_closed = output.copy_once(master).is_none();
        }
    }
}
