#![allow(unsafe_code)]
use super::{
    framing, process,
    registry::{Attachment, NamedRequest, Registry, run_ephemeral},
    user::resolve_user,
};
use crate::listener::Permit;
use firemage_guest_protocol::{
    ClientMessage, ServerMessage, validate_attach, validate_cwd, validate_open,
    validate_session_name, validate_session_version,
};
use std::{
    fs::File,
    io,
    os::fd::AsRawFd,
    sync::Arc,
    time::{Duration, Instant},
};

const HANDSHAKE: Duration = Duration::from_secs(10);

/// The listener's per-connection handler for the web-shell port.
pub fn handler(registry: Arc<Registry>) -> impl Fn(File, Permit) -> io::Result<()> + Send + Sync {
    move |socket, permit| serve(&registry, socket, permit)
}

/// One host connection: the first frame decides between a session attachment, `List` and `Kill`.
pub fn serve(registry: &Arc<Registry>, mut socket: File, permit: Permit) -> io::Result<()> {
    registry.ensure_enabled()?;
    framing::nonblocking(&socket)?;
    let mut incoming = Vec::new();
    let first = opening(&mut socket, &mut incoming);
    let attachment = Attachment::new(socket, incoming)?;
    match first {
        Ok(message) => dispatch(registry, message, attachment, permit),
        Err(error) => Err(refuse(attachment, error)),
    }
}

fn dispatch(
    registry: &Arc<Registry>,
    message: ClientMessage,
    mut attachment: Attachment,
    permit: Permit,
) -> io::Result<()> {
    match message {
        ClientMessage::List { version } => {
            if let Err(error) = validate_session_version(version) {
                return Err(refuse(attachment, error));
            }
            let sessions = registry.list();
            attachment.reply(&ServerMessage::Sessions { sessions })
        }
        ClientMessage::Kill { version, session } => {
            let killed = validate_session_version(version)
                .and_then(|()| validate_session_name(&session))
                .and_then(|()| registry.kill(&session));
            match killed {
                Ok(()) => attachment.reply(&ServerMessage::Killed),
                Err(error) => Err(refuse(attachment, error)),
            }
        }
        ClientMessage::Open {
            version,
            command,
            rows,
            cols,
        } => {
            if let Err(error) = validate_open(version, &command, rows, cols) {
                return Err(refuse(attachment, error));
            }
            attachment.size = (rows, cols);
            ephemeral(registry, &command, None, None, attachment, permit)
        }
        ClientMessage::Attach {
            version,
            session,
            command,
            user,
            cwd,
            rows,
            cols,
        } => {
            let valid = validate_attach(version, &command, user.as_deref(), rows, cols)
                .and_then(|()| session.as_deref().map_or(Ok(()), validate_session_name))
                .and_then(|()| cwd.as_deref().map_or(Ok(()), validate_cwd));
            if let Err(error) = valid {
                return Err(refuse(attachment, error));
            }
            attachment.size = (rows, cols);
            let Some(name) = session else {
                attachment.greeting = ServerMessage::Attached {
                    session: None,
                    created: true,
                };
                return ephemeral(
                    registry,
                    &command,
                    cwd.as_deref(),
                    user.as_deref(),
                    attachment,
                    permit,
                );
            };
            let request = NamedRequest {
                name,
                command,
                user,
                cwd,
            };
            registry
                .attach(request, attachment)
                .map_err(|(error, attachment)| match attachment {
                    Some(attachment) => refuse(*attachment, error),
                    None => error,
                })
        }
        _ => {
            let error = io::Error::other("expected Open, Attach, List or Kill as the first frame");
            Err(refuse(attachment, error))
        }
    }
}

// The connection thread spawns and then owns an ephemeral session until it ends.
fn ephemeral(
    registry: &Arc<Registry>,
    command: &[String],
    cwd: Option<&str>,
    user: Option<&str>,
    attachment: Attachment,
    permit: Permit,
) -> io::Result<()> {
    let started = registry.reserve_ephemeral().and_then(|slot| {
        let user = user.map(resolve_user).transpose()?;
        let group = registry
            .limits
            .mount_freezer
            .then(firemage_guest_workload::session_group)
            .transpose()?;
        let shell = process::start(
            command,
            cwd,
            user.as_ref(),
            group.as_ref(),
            &registry.overlay,
            attachment.size,
        )?;
        Ok((slot, shell))
    });
    let (slot, shell) = match started {
        Ok(started) => started,
        Err(error) => return Err(refuse(attachment, error)),
    };
    drop(permit);
    run_ephemeral(registry.clone(), slot, shell, attachment)
}

// Reads the first frame within the handshake timeout; later bytes stay in `incoming`.
fn opening(socket: &mut File, incoming: &mut Vec<u8>) -> io::Result<ClientMessage> {
    let started = Instant::now();
    loop {
        if let Some(message) = framing::next_message(incoming)? {
            return Ok(message);
        }
        let remaining = HANDSHAKE.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "guest handshake timed out",
            ));
        }
        let mut poll = libc::pollfd {
            fd: socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut poll, 1, remaining.as_millis().min(100) as _) };
        if !framing::receive(socket, incoming)? {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed before the opening frame",
            ));
        }
    }
}

/// Sends `error` as the connection's only reply and returns it for the log.
fn refuse(attachment: Attachment, error: io::Error) -> io::Error {
    let message = error.to_string();
    attachment.finish_blocking(Some(&ServerMessage::Error { message }));
    error
}
