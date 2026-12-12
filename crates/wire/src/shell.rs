use serde::{Deserialize, Serialize};

/// Body of `POST /v1/vms/{id}/shell/sessions`; the browser sends `{}`.
/// Every field is skipped when unset so newer clients stay readable by older servers.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShellAttachRequest {
    /// Replaces `web_terminal.command`; relative programs search the guest `PATH`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Guest account name or decimal uid; needs a guest helper from this release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Named session to create or attach; `None` is an ephemeral shell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    /// Attaches to the main workload (`workload.tty`); never with a session, command or user.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub main: bool,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for ShellAttachRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellAttachRequest")
            .field(
                "command",
                &self
                    .command
                    .as_ref()
                    .map(|c| firemage_redact::Items(c.len())),
            )
            .field("user", &self.user)
            .field("session", &self.session)
            .field("rows", &self.rows)
            .field("cols", &self.cols)
            .field("main", &self.main)
            .finish()
    }
}

/// What a shell request reaches; every host check branches on this, not on single fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellTarget {
    Ephemeral,
    Named(String),
    Main,
}

impl ShellTarget {
    /// Named sessions and `main` outlive the connection and can detach.
    pub fn is_persistent(&self) -> bool {
        !matches!(self, Self::Ephemeral)
    }

    /// The guest session name, `main` included.
    pub fn session(&self) -> Option<&str> {
        match self {
            Self::Ephemeral => None,
            Self::Named(name) => Some(name),
            Self::Main => Some(firemage_guest_protocol::RESERVED_SESSION),
        }
    }
}

impl ShellAttachRequest {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(command) = &self.command {
            firemage_guest_protocol::validate_command(command).map_err(|_| {
                firemage_errors::invalid!(
                    "shell command needs 1-64 arguments within limits and without NUL"
                )
            })?;
        }
        if let Some(user) = &self.user {
            firemage_guest_protocol::validate_user(user)
                .map_err(|_| firemage_errors::invalid!("invalid guest user name or uid"))?;
        }
        if let Some(session) = &self.session {
            firemage_guest_protocol::validate_session_name(session)
                .map_err(|error| firemage_errors::mark(firemage_errors::Kind::Invalid, error))?;
            firemage_errors::ensure_valid!(
                session != firemage_guest_protocol::RESERVED_SESSION,
                "session name main is reserved for the main workload"
            );
        }
        firemage_errors::ensure_valid!(
            !self.main || (self.session.is_none() && !self.is_override()),
            "attaching to the main process takes no session, command or user"
        );
        let (rows, cols) = self.size();
        firemage_guest_protocol::validate_size(rows, cols)
            .map_err(|error| firemage_errors::mark(firemage_errors::Kind::Invalid, error))?;
        Ok(())
    }

    pub fn target(&self) -> ShellTarget {
        match &self.session {
            _ if self.main => ShellTarget::Main,
            Some(name) => ShellTarget::Named(name.clone()),
            None => ShellTarget::Ephemeral,
        }
    }

    /// Initial terminal size, 24x80 when unset.
    pub fn size(&self) -> (u16, u16) {
        (self.rows.unwrap_or(24), self.cols.unwrap_or(80))
    }

    /// Whether the request changes what runs, not just the terminal size or session.
    pub fn is_override(&self) -> bool {
        self.command.is_some() || self.user.is_some()
    }
}

/// `GET /v1/vms/{id}/shell/sessions` lists these; the guest's own entry type, checked by the host.
pub use firemage_guest_protocol::{
    DetachReason, SessionExit as ShellSessionExit, SessionInfo as ShellSession,
    SessionState as ShellSessionState,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct WebShellSession {
    pub url: String,
    pub ticket: String,
}

/// The ticket is a short-lived bearer credential.
impl std::fmt::Debug for WebShellSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebShellSession")
            .field("url", &self.url)
            .field("ticket", &firemage_redact::Redacted)
            .finish()
    }
}

#[cfg(test)]
mod tests;
