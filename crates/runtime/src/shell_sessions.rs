use crate::Runtime;
use firemage_guest_protocol::{
    ClientMessage, MAX_FRAME_BYTES, MAX_SESSIONS, NO_SUCH_SESSION, SESSION_VERSION, ServerMessage,
    SessionInfo,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const EXCHANGE: Duration = Duration::from_secs(5);

/// Why a session list or kill failed at the guest; the server maps each to a status.
#[derive(Debug)]
pub enum ShellSessionError {
    NotFound,
    /// The helper predates named sessions; restarting the VM updates it.
    OldGuest,
    /// The guest could not be reached, timed out, or answered out of protocol.
    Unavailable(String),
    /// The guest refused, for example a session that is still starting. Untrusted text.
    Refused(String),
}

impl std::fmt::Display for ShellSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("no such shell session"),
            Self::OldGuest => f.write_str(
                "this VM runs an older guest helper; restart the VM to use named sessions",
            ),
            Self::Unavailable(reason) => write!(f, "guest shell unavailable: {reason}"),
            Self::Refused(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ShellSessionError {}

impl Runtime {
    /// Named sessions of a running VM, checked field by field: the guest is untrusted.
    pub async fn shell_sessions(&self, owner: &str, id: &str) -> anyhow::Result<Vec<SessionInfo>> {
        let list = ClientMessage::List {
            version: SESSION_VERSION,
        };
        let reply = self.shell_exchange(owner, id, &list).await?;
        let ServerMessage::Sessions { sessions } = reply else {
            return Err(unexpected(reply).into());
        };
        ensure_session_list(&sessions)?;
        Ok(sessions)
    }

    /// Hangs up a named session; the guest answers before its processes are gone.
    pub async fn kill_shell_session(
        &self,
        owner: &str,
        id: &str,
        name: &str,
    ) -> anyhow::Result<()> {
        firemage_guest_protocol::validate_session_name(name)?;
        let kill = ClientMessage::Kill {
            version: SESSION_VERSION,
            session: name.into(),
        };
        match self.shell_exchange(owner, id, &kill).await? {
            ServerMessage::Killed => {
                tracing::info!(vm = id, session = name, "shell session killed");
                Ok(())
            }
            reply => Err(unexpected(reply).into()),
        }
    }

    // One request and one reply within 5 s.
    async fn shell_exchange(
        &self,
        owner: &str,
        id: &str,
        message: &ClientMessage,
    ) -> anyhow::Result<ServerMessage> {
        // List and kill need only `web_terminal`; `main` is refused by name, not by target.
        let target = firemage_wire::ShellTarget::Ephemeral;
        self.ensure_shell_access(owner, id, &target).await?;
        let unavailable =
            |error: anyhow::Error| ShellSessionError::Unavailable(format!("{error:#}"));
        let (mut stream, _, _) = self
            .connect_shell(owner, id, &target)
            .await
            .map_err(unavailable)?;
        let reply = tokio::time::timeout(EXCHANGE, async {
            let mut bytes = Vec::new();
            firemage_guest_protocol::write_frame(&mut bytes, message)?;
            stream.write_all(&bytes).await?;
            let length = stream.read_u32().await? as usize;
            anyhow::ensure!(
                (1..=MAX_FRAME_BYTES).contains(&length),
                "invalid frame size"
            );
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).await?;
            anyhow::Ok(serde_json::from_slice::<ServerMessage>(&bytes)?)
        })
        .await
        .map_err(|_| ShellSessionError::Unavailable("the guest did not answer".into()))?
        .map_err(unavailable)?;
        Ok(reply)
    }
}

/// At most the protocol's slots plus the main workload's, each valid, and no duplicate names.
/// The bound is the protocol's, not the spec's: a restored helper keeps the limits it booted with.
pub(crate) fn ensure_session_list(sessions: &[SessionInfo]) -> Result<(), ShellSessionError> {
    let mut names: Vec<&str> = sessions
        .iter()
        .map(|session| session.name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let is_valid = sessions.len() <= MAX_SESSIONS as usize + 1
        && names.len() == sessions.len()
        && sessions.iter().all(|session| session.validate().is_ok());
    if !is_valid {
        return Err(ShellSessionError::Unavailable(
            "the guest sent an invalid session list".into(),
        ));
    }
    Ok(())
}

fn unexpected(reply: ServerMessage) -> ShellSessionError {
    match reply {
        ServerMessage::Error { message } if message == NO_SUCH_SESSION => {
            ShellSessionError::NotFound
        }
        ServerMessage::Error { message } if message.contains("unknown variant") => {
            ShellSessionError::OldGuest
        }
        ServerMessage::Error { message } => {
            ShellSessionError::Refused(message.chars().take(512).collect())
        }
        _ => ShellSessionError::Unavailable("the guest answered out of protocol".into()),
    }
}

#[cfg(test)]
mod tests;
