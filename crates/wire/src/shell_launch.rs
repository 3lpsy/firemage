use crate::{ShellAttachRequest, ShellSessionConfig, ShellTarget, WebTerminal};

/// What a shell connection runs, resolved from the request and the VM's `web_terminal`.
#[derive(Clone, PartialEq, Eq)]
pub struct ShellLaunch {
    pub target: ShellTarget,
    /// For `main` only a valid placeholder, which the guest ignores.
    pub command: Vec<String>,
    /// `None` runs as root.
    pub user: Option<String>,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for ShellLaunch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellLaunch")
            .field("target", &self.target)
            .field("command", &firemage_redact::Items(self.command.len()))
            .field("user", &self.user)
            .finish()
    }
}

impl ShellLaunch {
    /// Whether the guest needs the version 2 `Attach` frame; `Open` v1 cannot carry a user or
    /// a session, `main` included.
    pub fn needs_attach(&self) -> bool {
        self.user.is_some() || self.target.is_persistent()
    }
}

impl WebTerminal {
    /// A configured session runs its own command and user and refuses overrides; other shells
    /// take the request's, then the terminal defaults. `main` never runs as another user.
    pub fn launch(&self, request: &ShellAttachRequest) -> anyhow::Result<ShellLaunch> {
        let target = request.target();
        let (command, user) = match &target {
            ShellTarget::Main => (self.command.clone(), None),
            ShellTarget::Named(name) if self.sessions.contains_key(name) => {
                anyhow::ensure!(
                    !request.is_override(),
                    "session {name} is configured by the VM and takes no command or user; run `firemage vm shell VM --session {name}` without them"
                );
                self.configured(&self.sessions[name])
            }
            ShellTarget::Named(_) | ShellTarget::Ephemeral => (
                request
                    .command
                    .clone()
                    .unwrap_or_else(|| self.command.clone()),
                request.user.clone().or_else(|| self.user.clone()),
            ),
        };
        Ok(ShellLaunch {
            target,
            command,
            user,
        })
    }

    /// A configured session's command and user, with the terminal defaults filled in.
    pub(crate) fn configured(&self, session: &ShellSessionConfig) -> (Vec<String>, Option<String>) {
        (
            session
                .command
                .clone()
                .unwrap_or_else(|| self.command.clone()),
            session.user.clone().or_else(|| self.user.clone()),
        )
    }
}

#[cfg(test)]
#[path = "tests/shell_launch_tests.rs"]
mod tests;
