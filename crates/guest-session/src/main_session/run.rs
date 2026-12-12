#![allow(unsafe_code)]
use super::watch::watch;
use super::{
    fallback::Output,
    fd::{peer_uid, send_with_fds},
};
use crate::session::{ChildSetup, default_path, open_pty, prepare};
use firemage_guest_protocol::{
    MAIN_DONE_WAIT, MAIN_SOCKET, MainReply, MainRequest, SessionExit, program_summary, read_frame,
    write_frame,
};
use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// Where `--main` registers and how long it waits.
pub struct Options {
    pub socket: PathBuf,
    /// The helper must run as this uid (root in a guest).
    pub peer_uid: libc::uid_t,
    /// `setup.sh` starts the helper in the background just before the workload.
    pub connect_window: Duration,
    /// How long the helper may take to deliver the last output after the exit.
    pub done_wait: Duration,
    /// Where the PTY goes without a helper; `None` is stdout, init's console.
    pub output: Option<File>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            socket: MAIN_SOCKET.into(),
            peer_uid: 0,
            connect_window: Duration::from_secs(10),
            done_wait: MAIN_DONE_WAIT,
            output: None,
        }
    }
}

/// `firemage-guest --main -- COMMAND...`: runs the workload on a PTY the helper serves as session
/// `main` and exits with its status. Without a PTY it runs the command directly instead.
pub fn main(command: Vec<String>) -> io::Result<()> {
    if command.is_empty() {
        return Err(io::Error::other("--main requires a command after --"));
    }
    firemage_guest_workload::signals::install()?;
    match run(&command, &Options::default()) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            if let Some(code) = shutdown_code() {
                std::process::exit(code);
            }
            eprintln!(
                "[firemage] main process terminal unavailable ({error}); running without one"
            );
            let error = direct_command(&command).exec();
            if let Some(code) = shutdown_code() {
                std::process::exit(code);
            }
            Err(error)
        }
    }
}

/// Spawns `command` on a new PTY after registering its master, waits for it, and reports the
/// exit. The PTY goes to stdout instead whenever no helper serves it. Errors only before spawn.
pub fn run(command: &[String], options: &Options) -> io::Result<i32> {
    if let Some(code) = shutdown_code() {
        return Ok(code);
    }
    let mut output = Output(options.output.as_ref());
    // Init may ignore SIGCHLD, which would make the child unwaitable.
    unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    let (mut master, slave) = open_pty(24, 80)?;
    let mut link = match connect(command, &master, options) {
        Ok(stream) => Some(stream),
        Err(error) => {
            eprintln!(
                "[firemage] main process is not attachable ({error}); output goes to the console"
            );
            None
        }
    };
    if let Some(code) = shutdown_code() {
        return Ok(code);
    }
    let status = match spawn(command, &slave) {
        Ok(mut child) => {
            drop(slave);
            watch(&mut child, &mut master, &mut link, &mut output)
        }
        Err((code, error)) => {
            let _ = writeln!(
                &slave,
                "firemage-guest: cannot start {}: {error}",
                command[0]
            );
            drop(slave);
            SessionExit {
                code: Some(code),
                signal: None,
            }
        }
    };
    let reported = link.map(|stream| report(stream, status, options.done_wait));
    if !reported.is_some_and(|reported| reported.is_ok()) {
        output.drain(&mut master, Duration::from_millis(200));
    }
    Ok(status
        .code
        .unwrap_or_else(|| 128 + status.signal.unwrap_or(0)))
}

// Connects within the window, checks the helper's uid, and registers the master.
fn connect(command: &[String], master: &File, options: &Options) -> io::Result<UnixStream> {
    let deadline = Instant::now() + options.connect_window;
    let mut stream = loop {
        if shutdown_code().is_some() {
            return Err(io::Error::from_raw_os_error(libc::ESHUTDOWN));
        }
        match UnixStream::connect(&options.socket) {
            Ok(stream) => break stream,
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let uid = peer_uid(&stream)?;
    if uid != options.peer_uid {
        return Err(io::Error::other(format!(
            "the registration socket belongs to uid {uid}"
        )));
    }
    // The helper lists only the program; the argv may be long and may carry secrets.
    let mut frame = Vec::new();
    let program = program_summary(command);
    write_frame(&mut frame, &MainRequest::Register { program })?;
    send_with_fds(&stream, &frame, &[master.as_raw_fd()])?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    stream.set_read_timeout(Some(remaining.max(Duration::from_secs(2))))?;
    match read_frame(&mut stream)? {
        MainReply::Registered => Ok(stream),
        MainReply::Error { message } => Err(io::Error::other(message)),
        MainReply::Done => Err(io::Error::other("unexpected helper reply")),
    }
}

// Exit status 127 when the program is missing and 126 when it cannot run, as `sh` reports.
fn spawn(command: &[String], slave: &File) -> Result<Child, (i32, io::Error)> {
    if let Some(code) = shutdown_code() {
        return Err((code, io::Error::from_raw_os_error(libc::ESHUTDOWN)));
    }
    pty_command(command, slave)
        .and_then(|mut process| process.spawn())
        .map_err(|error| {
            let code = if let Some(signal) = firemage_guest_workload::signals::requested() {
                128 + signal
            } else if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
            (code, error)
        })
}

fn pty_command(command: &[String], slave: &File) -> io::Result<Command> {
    let stdio = || slave.try_clone().map(Stdio::from);
    let mut process = direct_command(command);
    process.stdin(stdio()?).stdout(stdio()?).stderr(stdio()?);
    // Init gets TERM=linux from the kernel; a TERM set in the spec environment wins.
    if std::env::var_os("TERM").is_none_or(|term| term == "linux") {
        process.env("TERM", "xterm-256color");
    }
    if let Some(path) = default_path(std::env::var_os("PATH").as_deref()) {
        process.env("PATH", path);
    }
    let setup = ChildSetup {
        group: None,
        credentials: None,
        cwd: None,
        parent_death: false,
    };
    prepare(&mut process, setup);
    Ok(process)
}

fn direct_command(command: &[String]) -> Command {
    let mut process = Command::new(&command[0]);
    process.args(&command[1..]);
    // The inherited latch is checked before PTY setup resets caught signals.
    unsafe {
        process.pre_exec(|| {
            if firemage_guest_workload::signals::requested().is_some() {
                return Err(io::Error::from_raw_os_error(libc::ESHUTDOWN));
            }
            Ok(())
        });
    }
    process
}

fn shutdown_code() -> Option<i32> {
    firemage_guest_workload::signals::requested()
        .map(|signal| 128 + signal)
        .or_else(|| firemage_guest_workload::ShutdownAdmission::is_shutdown().then_some(143))
}

// Sends the status and waits for `Done`; an error when the helper did not answer in time.
fn report(mut stream: UnixStream, exit: SessionExit, wait: Duration) -> io::Result<()> {
    write_frame(&mut stream, &MainRequest::Exited { exit })?;
    stream.set_read_timeout(Some(wait))?;
    match read_frame(&mut stream)? {
        MainReply::Done => Ok(()),
        _ => Err(io::Error::other("unexpected helper reply")),
    }
}

#[cfg(test)]
mod tests;
