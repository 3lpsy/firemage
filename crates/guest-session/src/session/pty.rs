#![allow(unsafe_code)]
use super::privileges::Credentials;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::fd::{AsRawFd, FromRawFd, RawFd},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    process::Command,
    time::Duration,
};

/// What a PTY child does between fork and exec besides becoming a session leader.
pub struct ChildSetup {
    /// An open `cgroup.procs` the child joins.
    pub group: Option<RawFd>,
    pub credentials: Option<Credentials>,
    /// Entered after the privilege drop, so the user's own access applies.
    pub cwd: Option<std::ffi::CString>,
    /// SIGKILL when the spawning thread exits; session shells set it, the main workload does not.
    pub parent_death: bool,
}

/// Resets signals and the mask, starts a session whose controlling terminal is stdin, then
/// applies `setup`. The privilege drop precedes `PR_SET_PDEATHSIG`, which a uid change clears.
pub fn prepare(process: &mut Command, setup: ChildSetup) {
    let parent = std::process::id() as libc::pid_t;
    // Only async-signal-safe calls may run between fork and exec.
    unsafe {
        process.pre_exec(move || {
            for signal in [
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGHUP,
                libc::SIGPIPE,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
            ] {
                libc::signal(signal, libc::SIG_DFL);
            }
            let mut mask = std::mem::zeroed();
            libc::sigemptyset(&mut mask);
            libc::sigprocmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut());
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if let Some(group) = setup.group
                && libc::write(group, b"0".as_ptr().cast(), 1) != 1
            {
                return Err(io::Error::last_os_error());
            }
            if let Some(credentials) = &setup.credentials {
                credentials.apply()?;
            }
            if let Some(cwd) = &setup.cwd
                && libc::chdir(cwd.as_ptr()) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if setup.parent_death {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
            }
            Ok(())
        });
    }
}

/// A new PTY pair at `rows` x `cols`. Both ends are opened close-on-exec, so a concurrent spawn
/// on another thread never inherits them and callers need no lock around their own spawns.
pub fn open_pty(rows: u16, cols: u16) -> io::Result<(File, File)> {
    let master = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open("/dev/ptmx")?;
    let unlock: libc::c_int = 0;
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSPTLCK as _, &unlock) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // The peer ioctl opens this master's own slave, never a path another pty could take.
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let slave = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGPTPEER as _, flags) };
    if slave < 0 {
        return Err(io::Error::last_os_error());
    }
    let slave = unsafe { File::from_raw_fd(slave) };
    resize(&master, rows, cols)?;
    Ok((master, slave))
}

/// Sets the terminal size; the kernel sends SIGWINCH only when it changes.
pub fn resize(master: &File, rows: u16, cols: u16) -> io::Result<()> {
    let size = window_size(rows, cols);
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Signals the terminal's foreground process group. `TIOCSIG` would be atomic, but a PTY
/// master accepts only SIGINT, SIGQUIT and SIGTSTP there.
pub fn signal_foreground(master: &File, signal: libc::c_int) -> io::Result<()> {
    let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    if group <= 0 || unsafe { libc::kill(-group, signal) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// One PTY master read.
pub enum Chunk {
    Data(usize),
    /// Nothing waiting now.
    Idle,
    /// Every slave is closed: EOF, or the EIO a master reports then.
    Closed,
}

/// Reads once from a master, blocking or not.
pub fn read_chunk(master: &mut File, buffer: &mut [u8]) -> Chunk {
    match master.read(buffer) {
        Ok(0) => Chunk::Closed,
        Ok(count) => Chunk::Data(count),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Chunk::Idle
        }
        Err(_) => Chunk::Closed,
    }
}

/// Waits up to `timeout` (`None`: forever) for `fd` to turn readable or hang up.
pub fn wait_readable(fd: RawFd, timeout: Option<Duration>) -> bool {
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout = timeout.map_or(-1, |wait| wait.as_millis().min(i32::MAX as u128) as i32);
    unsafe { libc::poll(&mut poll, 1, timeout) > 0 }
}

fn window_size(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}
