use super::{
    attachment::Attachment,
    leader::Leader,
    owner::Owner,
    session::Session,
    table::{EphemeralSlot, NamedRequest, Registry},
};
use crate::session::{framing::MAX_PENDING, process, process::Shell, user::resolve_user};
use firemage_guest_protocol::ServerMessage;
use std::{io, sync::Arc};

/// Transit space for live output when the configured scrollback is smaller.
pub(super) const MIN_RING: usize = 65_536;

/// Runs an ephemeral session on the calling thread, which spawned it, until it ends.
pub fn run_ephemeral(
    registry: Arc<Registry>,
    slot: EphemeralSlot,
    shell: Shell,
    attachment: Attachment,
) -> io::Result<()> {
    let mut owner = Owner::new(
        registry,
        None,
        Some(slot),
        Leader::Spawned(shell),
        MAX_PENDING,
    );
    owner.adopt(attachment);
    owner.run()
}

/// Frees the name if the owner thread panics, so the entry does not stay taken forever.
struct ReleaseOnPanic {
    registry: Arc<Registry>,
    name: String,
    session: Option<Arc<Session>>,
}

impl Drop for ReleaseOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.registry.release(&self.name, self.session.as_ref());
        }
    }
}

/// Body of a named session's owner thread: starts the process here, then serves it.
pub fn start_named(registry: Arc<Registry>, request: NamedRequest, attachment: Attachment) {
    let mut guard = ReleaseOnPanic {
        registry: registry.clone(),
        name: request.name.clone(),
        session: None,
    };
    let size = attachment.size;
    let started = (|| {
        let user = request.user.as_deref().map(resolve_user).transpose()?;
        let group = registry
            .limits
            .mount_freezer
            .then(firemage_guest_workload::session_group)
            .transpose()?;
        let session = Session::new(
            request.name.clone(),
            &request.command,
            request.user.clone(),
            size,
        )?;
        let shell = process::start(
            &request.command,
            request.cwd.as_deref(),
            user.as_ref(),
            group.as_ref(),
            &registry.overlay,
            size,
        )?;
        io::Result::Ok((session, shell))
    })();
    let (session, shell) = match started {
        Ok(started) => started,
        Err(error) => {
            registry.release(&request.name, None);
            let message = error.to_string();
            return attachment.finish_blocking(Some(&ServerMessage::Error { message }));
        }
    };
    let session = Arc::new(session);
    registry.publish(session.clone());
    guard.session = Some(session.clone());
    let capacity = registry.limits.scrollback.max(MIN_RING);
    let leader = Leader::Spawned(shell);
    let mut owner = Owner::new(registry, Some(session), None, leader, capacity);
    owner.adopt(attachment);
    if let Err(error) = owner.run() {
        eprintln!("web-shell session {}: {error}", request.name);
    }
}
