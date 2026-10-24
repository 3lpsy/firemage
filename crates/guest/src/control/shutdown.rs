use firemage_guest_control_protocol::{Command, Request, Response, ShutdownCapabilities, Status};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::Path,
};

// This handler runs only on the host-authenticated control listener, outside the workload cgroup.
pub(super) fn reply(request: &Request) -> Response {
    let supported = super::ensure_root()
        .and_then(|()| ensure_supervisor(Path::new("/proc")))
        .is_ok();
    let result = match request.command {
        Command::ShutdownCapabilities => Ok(()),
        Command::Shutdown if supported => {
            let result = unsafe { libc::kill(1, libc::SIGTERM) };
            if result == 0 {
                eprintln!("[firemage] shutdown delivered to the managed workload supervisor");
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
        _ => Err(io::Error::other(
            "this boot has no managed shutdown supervisor",
        )),
    };
    Response {
        version: request.version,
        request_id: request.request_id.clone(),
        status: Status::default(),
        error: result.err().map(|error| error.to_string()),
        shutdown: matches!(request.command, Command::ShutdownCapabilities).then_some(
            ShutdownCapabilities {
                managed_supervisor: supported,
            },
        ),
        usb: None,
        mount_capabilities: None,
        mount_progress: None,
    }
}

// PID 1 cannot be reused during this boot; executable identity and an installed handler pin its role.
fn ensure_supervisor(proc: &Path) -> io::Result<()> {
    let own = fs::metadata(proc.join("self/exe"))?;
    let init = fs::metadata(proc.join("1/exe"))?;
    if !own.is_file() || own.dev() != init.dev() || own.ino() != init.ino() {
        return Err(io::Error::other("PID 1 is not the current guest helper"));
    }
    let cmdline = read_bounded(&proc.join("1/cmdline"))?;
    let mut args = cmdline.split(|byte| *byte == 0);
    if args.next().is_none_or(|arg| arg.is_empty()) || args.next() != Some(b"--workload".as_slice())
    {
        return Err(io::Error::other(
            "PID 1 is not the managed workload supervisor",
        ));
    }
    let status = read_bounded(&proc.join("1/status"))?;
    let status = std::str::from_utf8(&status).map_err(io::Error::other)?;
    let uids = status.lines().find_map(|line| line.strip_prefix("Uid:"));
    let signals = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .and_then(|value| u64::from_str_radix(value.trim(), 16).ok());
    if !uids.is_some_and(|value| value.split_whitespace().collect::<Vec<_>>() == ["0"; 4])
        || !signals.is_some_and(|mask| mask & (1 << (libc::SIGTERM - 1)) != 0)
    {
        return Err(io::Error::other(
            "managed supervisor is not ready for shutdown",
        ));
    }
    Ok(())
}

fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(16_385).read_to_end(&mut bytes)?;
    if bytes.len() > 16_384 {
        return Err(io::Error::other(
            "supervisor process metadata exceeds limit",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "tests/shutdown_tests.rs"]
mod tests;
