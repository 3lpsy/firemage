#![allow(unsafe_code)]
use super::{
    overlay::Overlay,
    privileges::Credentials,
    pty::{self, ChildSetup, open_pty, prepare},
    user::GuestUser,
};
use std::{
    ffi::{CString, OsStr},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
};

/// Used only when the helper inherited no `PATH`; otherwise the image's own `PATH` applies.
pub const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitStatus {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// A PTY and its session leader. `PR_SET_PDEATHSIG` fires when the *thread* that spawned the
/// leader exits, so a session must be started on the thread that owns it until it is reaped.
pub struct Shell {
    pub master: File,
    pub child: Child,
    /// A pidfd that turns readable when the leader exits; `None` on kernels without pidfds.
    pub exit_fd: Option<OwnedFd>,
    pub(super) swept: bool,
}

impl Shell {
    /// Spawns `command` on a new PTY, as `user` when given; relative programs search `PATH`.
    /// `group` is an open `cgroup.procs` the leader joins before exec; `cwd` is entered as `user`.
    pub fn start(
        command: &[String],
        cwd: Option<&str>,
        user: Option<&GuestUser>,
        group: Option<&File>,
        overlay: &Overlay,
        rows: u16,
        cols: u16,
    ) -> io::Result<Self> {
        let credentials = user.map(Credentials::new).transpose()?;
        let cwd = cwd
            .map(|dir| {
                CString::new(dir).map_err(|_| io::Error::other("working directory contains NUL"))
            })
            .transpose()?;
        let admission = group
            .map(|_| firemage_guest_workload::ShutdownAdmission::open())
            .transpose()?;
        if let Some(admission) = &admission {
            admission.ensure_running()?;
        }
        let (master, slave) = open_pty(rows, cols)?;
        // A blocking write of queued input would stall the owner until the program reads.
        super::framing::nonblocking(&master)?;
        if let Some(user) = user {
            super::privileges::own_terminal(&slave, user)?;
        }
        let default = vec!["/bin/sh".to_owned(), "-i".to_owned()];
        let command = if command.is_empty() {
            &default
        } else {
            command
        };
        let mut process = Command::new(&command[0]);
        process
            .args(&command[1..])
            .env("TERM", "xterm-256color")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        if let Some(path) = default_path(std::env::var_os("PATH").as_deref()) {
            process.env("PATH", path);
        }
        overlay.apply(&mut process);
        if let Some(user) = user {
            process
                .env("HOME", &user.home)
                .env("USER", &user.name)
                .env("LOGNAME", &user.name)
                .env("SHELL", &user.shell);
        }
        let setup = ChildSetup {
            group: group.map(AsRawFd::as_raw_fd),
            credentials,
            cwd,
            parent_death: true,
        };
        if let Some(admission) = admission {
            unsafe {
                process.pre_exec(move || admission.ensure_running());
            }
        }
        prepare(&mut process, setup);
        let child = process.spawn()?;
        let exit_fd = pidfd_open(child.id());
        Ok(Self {
            master,
            child,
            exit_fd,
            swept: false,
        })
    }

    /// Keep the exited leader unreaped so its PID cannot be reused before cleanup.
    pub fn exit_status(&self) -> io::Result<Option<ExitStatus>> {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        if unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        } < 0
        {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(error);
        }
        if unsafe { info.si_pid() } == 0 {
            return Ok(None);
        }
        let status = unsafe { info.si_status() };
        Ok(Some(ExitStatus {
            code: (info.si_code == libc::CLD_EXITED).then_some(status),
            signal: matches!(info.si_code, libc::CLD_KILLED | libc::CLD_DUMPED).then_some(status),
        }))
    }

    pub fn signal_foreground(&self, signal: libc::c_int) -> io::Result<()> {
        pty::signal_foreground(&self.master, signal)
    }

    /// The hangup a closing terminal would deliver: SIGHUP and SIGCONT to the foreground group,
    /// and SIGHUP to the leader.
    pub fn hangup(&self) {
        let _ = self.signal_foreground(libc::SIGHUP);
        let _ = self.signal_foreground(libc::SIGCONT);
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGHUP);
        }
    }
}

/// `Shell::start` with the program named in errors, so an exec failure is not just ENOENT.
pub fn start(
    command: &[String],
    cwd: Option<&str>,
    user: Option<&GuestUser>,
    group: Option<&File>,
    overlay: &Overlay,
    (rows, cols): (u16, u16),
) -> io::Result<Shell> {
    if let Some(dir) = cwd.filter(|dir| !std::path::Path::new(dir).is_dir()) {
        let message = format!("working directory {dir} is not a directory");
        return Err(io::Error::new(io::ErrorKind::NotFound, message));
    }
    Shell::start(command, cwd, user, group, overlay, rows, cols).map_err(|error| {
        let program = command.first().map_or("/bin/sh", String::as_str);
        io::Error::new(error.kind(), format!("cannot start {program}: {error}"))
    })
}

/// A close-on-exec descriptor that turns readable when `pid` exits; `None` without pidfds.
pub fn pidfd_open(pid: u32) -> Option<OwnedFd> {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub fn default_path(inherited: Option<&OsStr>) -> Option<&'static str> {
    inherited
        .is_none_or(OsStr::is_empty)
        .then_some(DEFAULT_PATH)
}
