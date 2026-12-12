use crate::{
    ShellAttachRequest, ShellSessionConfig, ShellSessionDefinition, ShellTarget, WebTerminal,
};

/// What a shell connection runs, resolved from the request and the VM's sessions.
#[derive(Clone, PartialEq, Eq)]
pub struct ShellLaunch {
    pub target: ShellTarget,
    /// For `main` only a valid placeholder, which the guest ignores.
    pub command: Vec<String>,
    /// `None` runs as root.
    pub user: Option<String>,
    /// `None` keeps the guest default: the user's home, or the helper's directory for root.
    pub cwd: Option<String>,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for ShellLaunch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellLaunch")
            .field("target", &self.target)
            .field("command", &firemage_redact::Items(self.command.len()))
            .field("user", &self.user)
            .field("cwd", &self.cwd)
            .finish()
    }
}

impl ShellLaunch {
    /// Whether the guest needs the version 2 `Attach` frame; `Open` v1 cannot carry a user,
    /// a working directory or a session, `main` included.
    pub fn is_attach_needed(&self) -> bool {
        self.user.is_some() || self.cwd.is_some() || self.target.is_persistent()
    }
}

impl WebTerminal {
    /// A configured or added session runs its own definition and refuses overrides; other
    /// shells take the request's, then the terminal defaults. `main` never runs as another user.
    pub fn launch(
        &self,
        request: &ShellAttachRequest,
        added: &[ShellSessionDefinition],
    ) -> anyhow::Result<ShellLaunch> {
        let target = request.target();
        let definition = match &target {
            ShellTarget::Named(name) => self.definition(name, added),
            _ => None,
        };
        let (command, user, cwd) = match (&target, definition) {
            (ShellTarget::Main, _) => (self.command.clone(), None, None),
            (ShellTarget::Named(name), Some((_, session))) => {
                firemage_errors::ensure_valid!(
                    !request.is_override(),
                    "session {name} is defined on the VM and takes no command or user; run `firemage vm shell VM --session {name}` without them"
                );
                (session.command, session.user, session.cwd)
            }
            (ShellTarget::Named(_) | ShellTarget::Ephemeral, _) => (
                request
                    .command
                    .clone()
                    .unwrap_or_else(|| self.command.clone()),
                request.user.clone().or_else(|| self.user.clone()),
                None,
            ),
        };
        Ok(ShellLaunch {
            target,
            command,
            user,
            cwd,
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
mod tests;
