#![allow(unsafe_code)]
use super::fd::{is_pty_master, peer_uid, recv_with_fd};
use crate::session::{MainLink, Registry};
use firemage_guest_protocol::{
    FrameDecoder, MAX_MAIN_FRAME_BYTES, MainReply, MainRequest, is_valid_program, write_frame,
};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const DEADLINE: Duration = Duration::from_secs(10);

/// Where the helper takes the main workload's PTY from `--main`.
pub struct Registration {
    pub socket: PathBuf,
    /// Only this uid may register (root in a guest).
    pub peer_uid: libc::uid_t,
    /// Opened for the serial copy when set.
    pub console: Option<PathBuf>,
}

/// Binds the registration socket and serves it on its own thread, one peer at a time.
pub fn listen(registry: Arc<Registry>, registration: Registration) -> io::Result<()> {
    let directory = registration
        .socket
        .parent()
        .ok_or_else(|| io::Error::other("registration socket has no directory"))?;
    ensure_private_directory(directory)?;
    // `/run` may persist on an OCI root disk, so a previous boot's socket can remain.
    match fs::remove_file(&registration.socket) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(&registration.socket)?;
    fs::set_permissions(&registration.socket, fs::Permissions::from_mode(0o600))?;
    std::thread::Builder::new()
        .name("web-shell-main-register".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                if let Err(error) = serve(&registry, &registration, stream) {
                    eprintln!("main workload registration: {error}");
                }
            }
        })?;
    Ok(())
}

// A root-owned 0700 directory that is not a symlink.
fn ensure_private_directory(directory: &Path) -> io::Result<()> {
    if let Some(parent) = directory.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(directory)?;
    if !metadata.is_dir() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other(format!(
            "{} must be a directory owned by the guest helper",
            directory.display()
        )));
    }
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
}

// Answers `Registered` only once the slot is claimed and before the owner touches the
// stream; any refusal is answered with `Error`, best effort.
fn serve(
    registry: &Arc<Registry>,
    registration: &Registration,
    stream: UnixStream,
) -> io::Result<()> {
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    let reply = stream.try_clone()?;
    let registered = accept(registration, &stream).and_then(|(program, master)| {
        registry.register_main(&program, open_serial(registration), move || {
            write_frame(&mut &stream, &MainReply::Registered)?;
            MainLink::new(File::from(master), stream)
        })
    });
    if let Err(error) = &registered {
        let message = error.to_string();
        let _ = write_frame(&mut &reply, &MainReply::Error { message });
    }
    registered
}

// A registration from the expected uid with a valid program and a PTY master.
fn accept(registration: &Registration, stream: &UnixStream) -> io::Result<(String, OwnedFd)> {
    let uid = peer_uid(stream)?;
    if uid != registration.peer_uid {
        return Err(io::Error::other(format!(
            "refused a registration from uid {uid}"
        )));
    }
    let (program, master) = receive(stream)?;
    if !is_valid_program(&program) {
        return Err(io::Error::other("invalid main workload program"));
    }
    if !is_pty_master(master.as_raw_fd()) {
        return Err(io::Error::other(
            "the registered descriptor is not a terminal master",
        ));
    }
    Ok((program, master))
}

fn open_serial(registration: &Registration) -> Option<File> {
    let path = registration.console.as_deref()?;
    open_console(path)
        .inspect_err(|error| eprintln!("main workload serial copy: {error}"))
        .ok()
}

// One `Register` frame within `DEADLINE` overall; the descriptor arrives with its first byte.
fn receive(stream: &UnixStream) -> io::Result<(String, OwnedFd)> {
    let deadline = Instant::now() + DEADLINE;
    let mut buffer = [0; 1024];
    let (count, fd) = recv_with_fd(stream, &mut buffer)?;
    let mut incoming = FrameDecoder::new(MAX_MAIN_FRAME_BYTES);
    incoming.push(&buffer[..count]);
    loop {
        match incoming.take_frame()? {
            Some(MainRequest::Register { program }) => return Ok((program, fd)),
            Some(MainRequest::Exited { .. }) => {
                return Err(io::Error::other("expected a Register frame"));
            }
            None => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "registration timed out",
            ));
        }
        stream.set_read_timeout(Some(remaining))?;
        let count = (&*stream).read(&mut buffer)?;
        if count == 0 {
            return Err(io::Error::other("registration ended early"));
        }
        incoming.push(&buffer[..count]);
    }
}

/// The helper's own console description, so non-blocking writes never touch init's stdout.
fn open_console(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(path)
}
