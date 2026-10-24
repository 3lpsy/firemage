use super::attachment::Attachment;
use firemage_guest_protocol::{SessionInfo, SessionState, program_summary};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{Mutex, MutexGuard},
};

/// What a running named session shares between its owner thread and connection threads.
pub struct Session {
    pub name: Option<String>,
    program: String,
    user: Option<String>,
    started: u64,
    wake: OwnedFd,
    shared: Mutex<Shared>,
}

/// Requests for the owner (new attachments, kill) and the state `List` reports.
#[derive(Default)]
pub struct Shared {
    pub pending: Vec<Attachment>,
    pub kill: bool,
    pub attached: bool,
    pub size: (u16, u16),
}

impl Session {
    pub fn new(
        name: Option<String>,
        command: &[String],
        user: Option<String>,
        size: (u16, u16),
    ) -> io::Result<Self> {
        // CLOEXEC: a shell spawned later must not inherit another session's wakeup.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        Ok(Self {
            name,
            program: program_summary(command),
            user,
            started,
            wake: unsafe { OwnedFd::from_raw_fd(fd) },
            shared: Mutex::new(Shared {
                size,
                ..Default::default()
            }),
        })
    }

    /// The main workload's session; named sessions can never take its name.
    pub fn is_main(&self) -> bool {
        self.name.as_deref() == Some(firemage_guest_protocol::RESERVED_SESSION)
    }

    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Queues an attachment for the owner, which sends its greeting and takes over.
    pub fn hand_over(&self, attachment: Attachment) {
        self.shared().pending.push(attachment);
        self.wake();
    }

    pub fn request_kill(&self) {
        self.shared().kill = true;
        self.wake();
    }

    pub fn wake_fd(&self) -> RawFd {
        self.wake.as_raw_fd()
    }

    pub fn drain_wake(&self) {
        let mut value = 0u64;
        unsafe { libc::eventfd_read(self.wake.as_raw_fd(), &mut value) };
    }

    pub(super) fn wake(&self) {
        unsafe { libc::eventfd_write(self.wake.as_raw_fd(), 1) };
    }

    /// The listing entry; `exit` is set for tombstones.
    pub fn info(&self, exit: Option<firemage_guest_protocol::SessionExit>) -> SessionInfo {
        let shared = self.shared();
        SessionInfo {
            name: self.name.clone().unwrap_or_default(),
            state: if exit.is_some() {
                SessionState::Exited
            } else {
                SessionState::Running
            },
            attached: shared.attached && exit.is_none(),
            rows: shared.size.0,
            cols: shared.size.1,
            started: self.started,
            program: self.program.clone(),
            user: self.user.clone(),
            exit,
        }
    }
}
