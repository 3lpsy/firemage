#![allow(unsafe_code)]
use std::{
    io,
    os::unix::process::ExitStatusExt,
    process::{Command, ExitStatus},
};

pub(super) fn wait(command: &mut Command) -> io::Result<ExitStatus> {
    if std::process::id() == 1 {
        wait_as_init(command)
    } else {
        wait_child(command, false)
    }
}

/// Only the single-threaded workload supervisor owns all child statuses. Session services
/// must keep their leaders waitable until each session finishes its own cleanup.
pub(super) fn wait_as_init(command: &mut Command) -> io::Result<ExitStatus> {
    if unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    wait_child(command, true)
}

pub(super) fn shutdown_status() -> ExitStatus {
    ExitStatus::from_raw(
        (128 + firemage_guest_workload::signals::requested().unwrap_or(libc::SIGTERM)) << 8,
    )
}

fn wait_child(command: &mut Command, init: bool) -> io::Result<ExitStatus> {
    if firemage_guest_workload::signals::requested().is_some() {
        super::workload_shutdown::terminate(|| Ok(()));
        return Ok(shutdown_status());
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) if firemage_guest_workload::signals::requested().is_some() => {
            super::workload_shutdown::terminate(|| Ok(()));
            return Ok(shutdown_status());
        }
        Err(error) => return Err(error),
    };
    let mut main_status = None;
    loop {
        if firemage_guest_workload::signals::requested().is_some() {
            super::workload_shutdown::terminate(|| reap(&mut child, init, &mut main_status));
            return Ok(main_status.unwrap_or_else(shutdown_status));
        }
        reap(&mut child, init, &mut main_status)?;
        if let Some(status) = main_status {
            return Ok(status);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn reap(
    child: &mut std::process::Child,
    init: bool,
    main: &mut Option<ExitStatus>,
) -> io::Result<()> {
    if !init {
        if main.is_none() {
            *main = child.try_wait()?;
        }
        return Ok(());
    }
    for _ in 0..256 {
        let mut status = 0;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        if pid == 0 {
            return Ok(());
        }
        if pid < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ECHILD) && main.is_some() {
                return Ok(());
            }
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if pid == child.id() as libc::pid_t {
            *main = Some(ExitStatus::from_raw(status));
        }
    }
    Ok(())
}
