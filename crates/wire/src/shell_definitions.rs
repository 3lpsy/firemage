use crate::{ShellSessionConfig, WebTerminal};
use serde::{Deserialize, Serialize};

/// A named session with everything it runs. Added sessions are stored per VM outside its
/// definition: the body of `POST /v1/vms/{id}/shell/added-sessions` and one row of its list.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShellSessionDefinition {
    pub name: String,
    /// argv, never a shell string; the executable is an absolute guest path.
    pub command: Vec<String>,
    /// Guest account; the terminal's default user when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Absolute guest directory; the user's home, or the helper's directory for root, when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for ShellSessionDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellSessionDefinition")
            .field("name", &self.name)
            .field("command", &firemage_redact::Items(self.command.len()))
            .field("user", &self.user)
            .field("cwd", &self.cwd)
            .finish()
    }
}

/// Where a named session is defined: the VM definition, or added on the running VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSource {
    Configured,
    Added,
}

impl ShellSessionDefinition {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_guest_protocol::validate_session_name(&self.name)
            .map_err(|error| firemage_errors::mark(firemage_errors::Kind::Invalid, error))?;
        firemage_errors::ensure_valid!(
            self.name != firemage_guest_protocol::RESERVED_SESSION,
            "session name main is reserved for the main workload"
        );
        crate::terminal::ensure_absolute_command(&self.command)?;
        crate::terminal::ensure_user(self.user.as_deref())?;
        crate::terminal::ensure_cwd(self.cwd.as_deref())
    }
}

impl WebTerminal {
    /// The configured or added session `name` with the terminal defaults filled in; a
    /// configured session shadows an added one, which `ensure_can_add` prevents.
    pub fn definition(
        &self,
        name: &str,
        added: &[ShellSessionDefinition],
    ) -> Option<(SessionSource, ShellSessionDefinition)> {
        if let Some(session) = self.sessions.get(name) {
            return Some((SessionSource::Configured, self.resolve(name, session)));
        }
        added
            .iter()
            .find(|session| session.name == name)
            .map(|session| {
                let mut session = session.clone();
                session.user = session.user.or_else(|| self.user.clone());
                (SessionSource::Added, session)
            })
    }

    /// Every configured session by name, then every added one by name.
    pub fn definitions(
        &self,
        added: &[ShellSessionDefinition],
    ) -> Vec<(SessionSource, ShellSessionDefinition)> {
        let mut rows: Vec<_> = self
            .sessions
            .iter()
            .map(|(name, session)| (SessionSource::Configured, self.resolve(name, session)))
            .collect();
        let mut extra: Vec<_> = added
            .iter()
            .filter_map(|session| self.definition(&session.name, added))
            .filter(|(source, _)| *source == SessionSource::Added)
            .collect();
        extra.sort_by(|a, b| a.1.name.cmp(&b.1.name));
        rows.extend(extra);
        rows
    }

    /// The starting point of a new session `name`: a copy of the configured or added session
    /// `from`, or of the default shell. The copy keeps its resolved command, user and cwd.
    pub fn template(
        &self,
        name: &str,
        from: Option<&str>,
        added: &[ShellSessionDefinition],
    ) -> anyhow::Result<ShellSessionDefinition> {
        let mut template = match from {
            None => ShellSessionDefinition {
                name: String::new(),
                command: self.command.clone(),
                user: self.user.clone(),
                cwd: None,
            },
            Some(from) => self
                .definition(from, added)
                .map(|(_, session)| session)
                .ok_or_else(|| {
                    firemage_errors::invalid!("session {from} is not configured or added")
                })?,
        };
        template.name = name.to_owned();
        Ok(template)
    }

    /// Refuses a name already in use and a session beyond `max_sessions`, counting configured
    /// and added sessions together so every one of them can run.
    pub fn ensure_can_add(
        &self,
        session: &ShellSessionDefinition,
        added: &[ShellSessionDefinition],
    ) -> anyhow::Result<()> {
        session.validate()?;
        firemage_errors::ensure_valid!(
            !self.sessions.contains_key(&session.name),
            "session {} is configured by the VM; change it in the VM configuration",
            session.name
        );
        firemage_errors::ensure_valid!(
            !added.iter().any(|row| row.name == session.name),
            "session {} already exists",
            session.name
        );
        firemage_errors::ensure_valid!(
            self.sessions.len() + added.len() < self.max_sessions as usize,
            "this VM holds at most {} named sessions (web_terminal.max_sessions), configured and added together",
            self.max_sessions
        );
        Ok(())
    }

    fn resolve(&self, name: &str, session: &ShellSessionConfig) -> ShellSessionDefinition {
        let (command, user) = self.configured(session);
        ShellSessionDefinition {
            name: name.to_owned(),
            command,
            user,
            cwd: session.cwd.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
