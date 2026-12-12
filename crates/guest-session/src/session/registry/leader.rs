use super::budget::Budget;
use crate::session::{
    process::{ExitStatus, Shell},
    pty::{self, Chunk},
};
use firemage_guest_protocol::{
    FrameDecoder, MAX_MAIN_FRAME_BYTES, MainReply, MainRequest, write_frame,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

/// Status recorded when `--main` ends without a report.
const UNKNOWN: ExitStatus = ExitStatus {
    code: None,
    signal: None,
};

/// The process a session owner serves: a shell it spawned, or the main workload whose PTY
/// `firemage-guest --main` registered. Only a spawned shell is ever signalled or swept.
pub enum Leader {
    Spawned(Shell),
    Registered(MainLink),
}

impl Leader {
    pub fn master(&self) -> &File {
        match self {
            Self::Spawned(shell) => &shell.master,
            Self::Registered(link) => &link.master,
        }
    }

    pub fn master_mut(&mut self) -> &mut File {
        match self {
            Self::Spawned(shell) => &mut shell.master,
            Self::Registered(link) => &mut link.master,
        }
    }

    /// Turns readable when the leader exits: a pidfd, or the `--main` link.
    pub fn exit_fd(&self) -> Option<RawFd> {
        match self {
            Self::Spawned(shell) => shell.exit_fd.as_ref().map(AsRawFd::as_raw_fd),
            Self::Registered(link) => Some(link.stream.as_raw_fd()),
        }
    }

    pub fn exit_status(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            Self::Spawned(shell) => shell.exit_status(),
            Self::Registered(link) => Ok(link.exit_status()),
        }
    }

    pub fn resize(&self, rows: u16, cols: u16) -> io::Result<()> {
        pty::resize(self.master(), rows, cols)
    }

    pub fn signal_foreground(&self, signal: libc::c_int) -> io::Result<()> {
        pty::signal_foreground(self.master(), signal)
    }

    /// A registered workload is never hung up; only the lifecycle verbs end it.
    pub fn hangup(&self) {
        if let Self::Spawned(shell) = self {
            shell.hangup();
        }
    }

    pub fn is_registered(&self) -> bool {
        matches!(self, Self::Registered(_))
    }
}

/// The main workload's PTY master and its link to `--main`, which reports the exit and waits
/// for `Done`. Dropping it without `Done` makes `--main` drain the PTY to the console itself.
pub struct MainLink {
    pub master: File,
    stream: UnixStream,
    incoming: FrameDecoder,
}

impl MainLink {
    pub fn new(master: File, stream: UnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        crate::session::nonblocking(&master)?;
        Ok(Self {
            master,
            stream,
            incoming: FrameDecoder::new(MAX_MAIN_FRAME_BYTES),
        })
    }

    // The reported status once `Exited` arrives; unknown when the link ends or misbehaves.
    fn exit_status(&mut self) -> Option<ExitStatus> {
        let mut buffer = [0; 512];
        loop {
            // A frame already received counts even when the link closed right behind it.
            match self.incoming.take_frame() {
                Ok(Some(MainRequest::Exited { exit })) => {
                    return Some(ExitStatus {
                        code: exit.code,
                        signal: exit.signal,
                    });
                }
                Ok(Some(MainRequest::Register { .. })) | Err(_) => return Some(UNKNOWN),
                Ok(None) => {}
            }
            match self.stream.read(&mut buffer) {
                Ok(0) => return Some(UNKNOWN),
                Ok(count) => self.incoming.push(&buffer[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return None,
                Err(_) => return Some(UNKNOWN),
            }
        }
    }

    /// Answers `Done`, then drains the PTY for processes the workload left behind, so they
    /// are not hung up by its close, within the serial copy's `budget`.
    pub fn finish(self, console: Option<File>, budget: Budget) {
        let mut stream = self.stream;
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = write_frame(&mut stream, &MainReply::Done);
        drop(stream);
        let master = self.master;
        let _ = std::thread::Builder::new()
            .name("web-shell-main-rest".into())
            .spawn(move || leftover(master, console, budget));
    }
}

/// Copies late output to the console, best effort, until every slave is closed. Over budget it
/// stops reading, so a leftover writer blocks on the full terminal as it would on the console.
pub(super) fn leftover(mut master: File, console: Option<File>, mut budget: Budget) {
    let mut buffer = [0; 8192];
    loop {
        if let Some(at) = budget.ready_at() {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
        }
        pty::wait_readable(master.as_raw_fd(), None);
        let allowed = budget.available(Instant::now()).min(buffer.len());
        if allowed == 0 {
            continue;
        }
        match pty::read_chunk(&mut master, &mut buffer[..allowed]) {
            Chunk::Data(count) => {
                budget.spend(count);
                if let Some(mut console) = console.as_ref() {
                    let _ = console.write(&buffer[..count]);
                }
            }
            Chunk::Idle => {}
            Chunk::Closed => return,
        }
    }
}
