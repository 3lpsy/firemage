use firemage_guest_protocol::{ClientMessage, SESSION_VERSION, ServerMessage, VERSION};
use firemage_wire::{ShellAttachRequest, ShellLaunch};

pub(super) const OLD_GUEST: &str = "this VM runs an older guest helper; restart the VM to use guest users, named sessions or session working directories";

/// The first guest frame for a resolved launch. `Open` v1 is kept for anything it can express,
/// so running VMs with an older helper keep working; `Attach` v2 carries what v1 cannot (a user,
/// a named session or `main`). For `main` the guest ignores `command`, a valid placeholder.
pub(super) fn opening(request: &ShellAttachRequest, launch: ShellLaunch) -> ClientMessage {
    let (rows, cols) = request.size();
    if !launch.is_attach_needed() {
        return ClientMessage::Open {
            version: VERSION,
            command: launch.command,
            rows,
            cols,
        };
    }
    ClientMessage::Attach {
        version: SESSION_VERSION,
        session: launch.target.session().map(str::to_owned),
        command: launch.command,
        user: launch.user,
        cwd: launch.cwd,
        rows,
        cols,
    }
}

/// Whether an old helper's error means it predates `Attach`, named sessions or `cwd`.
pub(super) fn is_old_guest(message: &str) -> bool {
    message.contains("unknown variant")
        || message.contains("unknown field `cwd`")
        || message.contains("need a newer guest helper")
}

/// Enforces one readiness reply matching the opening frame before any other frame, and ends
/// the relay's view of the guest after `Exit`, `Error` or `Detached`.
pub(super) struct Readiness {
    attach: bool,
    session: Option<String>,
    ready: bool,
}

impl Readiness {
    pub(super) fn new(opening: &ClientMessage) -> Self {
        let (attach, session) = match opening {
            ClientMessage::Attach { session, .. } => (true, session.clone()),
            _ => (false, None),
        };
        Self {
            attach,
            session,
            ready: false,
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        self.ready
    }

    /// Passes a guest frame on, or fails the relay. Old helpers' refusals become a restart hint,
    /// and an ephemeral `Attached` becomes `ready` for clients that predate sessions.
    pub(super) fn check(&mut self, frame: ServerMessage) -> anyhow::Result<ServerMessage> {
        match &frame {
            ServerMessage::Ready => {
                anyhow::ensure!(!self.ready && !self.attach, "unexpected guest readiness");
                self.ready = true;
            }
            ServerMessage::Attached { session, .. } => {
                anyhow::ensure!(
                    !self.ready && self.attach && *session == self.session,
                    "guest readiness does not match the opening frame"
                );
                self.ready = true;
                if self.session.is_none() {
                    return Ok(ServerMessage::Ready);
                }
            }
            ServerMessage::Error { message }
                if self.attach && !self.ready && is_old_guest(message) =>
            {
                return Ok(ServerMessage::Error {
                    message: OLD_GUEST.into(),
                });
            }
            ServerMessage::Error { .. } => (),
            ServerMessage::Detached { .. } => {
                anyhow::ensure!(
                    self.ready && self.session.is_some(),
                    "guest detached a session it did not attach"
                );
            }
            ServerMessage::Sessions { .. } | ServerMessage::Killed => {
                anyhow::bail!("guest sent a session reply on a shell connection")
            }
            ServerMessage::Output { .. } | ServerMessage::Exit { .. } => {
                anyhow::ensure!(self.ready, "guest shell did not send readiness")
            }
        }
        Ok(frame)
    }
}

/// Frames after which the guest has nothing more for this connection.
pub(super) fn is_final(frame: &ServerMessage) -> bool {
    matches!(
        frame,
        ServerMessage::Exit { .. } | ServerMessage::Error { .. } | ServerMessage::Detached { .. }
    )
}
