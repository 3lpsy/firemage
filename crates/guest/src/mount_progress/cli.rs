use super::{
    deadline::{REQUEST_DEADLINE, Socket},
    socket::SOCKET,
    wait::{Failure, Selection},
    wire,
};
use firemage_mount_types::VmMountStatus;
use std::{
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

const HELP: &str = "Usage: firemage-guest mounts status [GUEST_PATH] [--json]\n       firemage-guest mounts wait [GUEST_PATH] --timeout SECONDS [--json]\nWait observes initial reconciliation for the current run and binding. Later changes and disconnections may leave the directory out of date.";

pub(crate) fn command(arguments: Vec<String>) -> u8 {
    let stdout = io::stdout();
    let mut output = stdout.lock();
    match run(arguments, &mut output) {
        Ok(()) => 0,
        Err((code, message)) => {
            eprintln!("firemage-guest: {message}");
            code
        }
    }
}

fn run(arguments: Vec<String>, output: &mut impl Write) -> Result<(), Failure> {
    if arguments.as_slice() == ["--help"] || arguments.as_slice() == ["-h"] {
        writeln!(output, "{HELP}").map_err(|_| (5, "Could not write mount status."))?;
        return Ok(());
    }
    let options = Options::parse(arguments)?;
    let deadline = Instant::now() + options.timeout.unwrap_or(REQUEST_DEADLINE);
    let mut selection = None;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err((4, "Mount synchronization timed out."));
        }
        let mut socket = Socket::connect(Path::new(SOCKET), remaining.min(REQUEST_DEADLINE))
            .map_err(|_| (5, "Mount status helper is unavailable."))?;
        let mut status =
            wire::query(&mut socket).map_err(|_| (5, "Mount status helper is unavailable."))?;
        if options.timeout.is_none() {
            if let Some(path) = &options.path
                && !status.mounts.iter().any(|mount| &mount.guest_path == path)
            {
                return Err((3, "Unknown mount attachment."));
            }
            if let Some(path) = &options.path {
                status.mounts.retain(|mount| &mount.guest_path == path);
            }
            print(&status, options.json, output)?;
            return Ok(());
        }
        if selection.is_none() {
            selection = Some(Selection::new(&status, options.path.as_deref())?);
        }
        if selection
            .as_ref()
            .expect("selection was initialized")
            .is_complete(&status)?
        {
            if let Some(path) = &options.path {
                status.mounts.retain(|mount| &mount.guest_path == path);
            }
            print(&status, options.json, output)?;
            return Ok(());
        }
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(100)),
        );
    }
}

pub(super) fn print(
    status: &VmMountStatus,
    json: bool,
    output: &mut impl Write,
) -> Result<(), Failure> {
    let error = (5, "Could not write mount status.");
    if json {
        serde_json::to_writer(&mut *output, status).map_err(|_| error)?;
        writeln!(output).map_err(|_| error)?;
    } else {
        writeln!(
            output,
            "Mount status: {:?}; run: {:?}.",
            status.availability, status.phase
        )
        .map_err(|_| error)?;
        for mount in &status.mounts {
            writeln!(
                output,
                "{}: initial {:?}, health {:?}",
                mount.guest_path, mount.initial, mount.health
            )
            .map_err(|_| error)?;
        }
    }
    Ok(())
}

pub(super) struct Options {
    pub(super) path: Option<String>,
    pub(super) timeout: Option<Duration>,
    pub(super) json: bool,
}

impl Options {
    pub(super) fn parse(arguments: Vec<String>) -> Result<Self, Failure> {
        let mut arguments = arguments.into_iter();
        let wait = match arguments.next().as_deref() {
            Some("status") => false,
            Some("wait") => true,
            _ => return Err((2, HELP)),
        };
        let mut options = Self {
            path: None,
            timeout: None,
            json: false,
        };
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--json" if !options.json => options.json = true,
                "--timeout" if wait && options.timeout.is_none() => {
                    let seconds = arguments
                        .next()
                        .and_then(|value| value.parse::<u64>().ok())
                        .filter(|seconds| (1..=86400).contains(seconds))
                        .ok_or((2, "--timeout requires 1-86400 seconds."))?;
                    options.timeout = Some(Duration::from_secs(seconds));
                }
                path if firemage_mount_types::is_absolute_path(path) && options.path.is_none() => {
                    options.path = Some(path.into())
                }
                _ => return Err((2, HELP)),
            }
        }
        if wait && options.timeout.is_none() {
            return Err((2, "mounts wait requires --timeout SECONDS."));
        }
        Ok(options)
    }
}
