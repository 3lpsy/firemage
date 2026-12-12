use firemage_guest_protocol::{
    DEFAULT_MAX_SESSIONS, DEFAULT_SCROLLBACK_KIB, MainConfig, TerminalConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const TERMINAL_INPUT_MAX_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalState {
    Disabled,
    NotRunning,
    Available,
    RestartRequired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalStatus {
    pub state: TerminalState,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalInput {
    pub input: String,
}

/// Serial keystrokes include passwords; only the size prints.
impl std::fmt::Debug for TerminalInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalInput")
            .field("input", &firemage_redact::Len(self.input.len()))
            .finish()
    }
}

impl TerminalInput {
    pub fn validate(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            !self.input.is_empty() && self.input.len() <= TERMINAL_INPUT_MAX_BYTES,
            "terminal input must contain 1-4096 bytes"
        );
        Ok(())
    }
}

/// Fields left at their defaults are omitted, so snapshot records and exports taken before
/// they existed still compare equal.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct WebTerminal {
    /// Ephemeral shells and sessions that set no command of their own.
    pub command: Vec<String>,
    /// Guest account for shells that name none; root when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Named and ephemeral PTYs together, 1-32.
    #[serde(skip_serializing_if = "is_default_sessions")]
    pub max_sessions: u32,
    /// Replay window per named session, 0-4096 KiB.
    #[serde(skip_serializing_if = "is_default_scrollback")]
    pub scrollback_kib: u32,
    /// Ends a running session left detached this long; 0 never does. Guest monotonic time, so
    /// a long pause or a restore can make it fire right after resume.
    #[serde(skip_serializing_if = "is_zero")]
    pub detached_timeout_secs: u64,
    /// Named sessions the VM defines; clients select them by name and cannot change what runs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sessions: BTreeMap<String, ShellSessionConfig>,
}

/// One configured session; unset fields fall back to `web_terminal.command` and `user`.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ShellSessionConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Absolute guest directory; the user's home, or the helper's directory for root, when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for ShellSessionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellSessionConfig")
            .field(
                "command",
                &self
                    .command
                    .as_ref()
                    .map(|c| firemage_redact::Items(c.len())),
            )
            .field("user", &self.user)
            .field("cwd", &self.cwd)
            .finish()
    }
}

impl std::fmt::Debug for WebTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebTerminal")
            .field("command", &firemage_redact::Items(self.command.len()))
            .field("user", &self.user)
            .field("max_sessions", &self.max_sessions)
            .field("scrollback_kib", &self.scrollback_kib)
            .field("detached_timeout_secs", &self.detached_timeout_secs)
            .field("sessions", &self.sessions)
            .finish()
    }
}

impl Default for WebTerminal {
    fn default() -> Self {
        Self {
            command: vec!["/bin/sh".into(), "-i".into()],
            user: None,
            max_sessions: DEFAULT_MAX_SESSIONS,
            scrollback_kib: DEFAULT_SCROLLBACK_KIB,
            detached_timeout_secs: 0,
            sessions: BTreeMap::new(),
        }
    }
}

impl WebTerminal {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure_absolute_command(&self.command)
            .map_err(|error| firemage_errors::invalid!("web terminal {error}"))?;
        ensure_user(self.user.as_deref())
            .map_err(|error| firemage_errors::invalid!("web_terminal.{error}"))?;
        firemage_guest_protocol::validate_limits(
            self.max_sessions,
            self.scrollback_kib,
            self.detached_timeout_secs,
        )
        .map_err(|error| firemage_errors::invalid!("web_terminal: {error}"))?;
        firemage_errors::ensure_valid!(
            self.sessions.len() <= self.max_sessions as usize,
            "web_terminal.sessions: at most max_sessions ({}) sessions",
            self.max_sessions
        );
        for (name, session) in &self.sessions {
            firemage_guest_protocol::validate_session_name(name)
                .map_err(|error| firemage_errors::invalid!("web_terminal.sessions: {error}"))?;
            firemage_errors::ensure_valid!(
                name != firemage_guest_protocol::RESERVED_SESSION,
                "web_terminal.sessions: main is reserved for the main workload"
            );
            session.validate().map_err(|error| {
                firemage_errors::invalid!("web_terminal.sessions.{name}.{error}")
            })?;
        }
        Ok(())
    }

    /// The helper's `terminal.json`; `mount_freezer` puts named sessions under the mount freezer,
    /// and `main` comes from a TTY workload.
    pub fn config(&self, mount_freezer: bool, main: Option<MainConfig>) -> TerminalConfig {
        TerminalConfig {
            max_sessions: self.max_sessions,
            scrollback_kib: self.scrollback_kib,
            detached_timeout_secs: self.detached_timeout_secs,
            mount_freezer,
            main,
        }
    }
}

impl ShellSessionConfig {
    fn validate(&self) -> anyhow::Result<()> {
        if let Some(command) = &self.command {
            ensure_absolute_command(command)?;
        }
        ensure_user(self.user.as_deref())?;
        ensure_cwd(self.cwd.as_deref())
    }
}

/// Snapshot restores compare only what a booted helper keeps: whether the terminal exists and
/// its session limits. Commands, users and sessions are resolved on every connection.
pub fn ensure_same_terminal_limits(
    saved: Option<&WebTerminal>,
    target: Option<&WebTerminal>,
) -> anyhow::Result<()> {
    let limits = |terminal: Option<&WebTerminal>| terminal.map(|t| t.config(false, None));
    firemage_errors::ensure_valid!(
        limits(saved) == limits(target),
        "web_terminal settings changed since this snapshot; restore them to restore it"
    );
    Ok(())
}

// Error texts start with the field name so callers can prefix its path.
pub(crate) fn ensure_absolute_command(command: &[String]) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        firemage_guest_protocol::validate_command(command).is_ok(),
        "command needs 1-64 arguments within limits and without NUL"
    );
    firemage_errors::ensure_valid!(
        command[0].starts_with('/') && command[0].len() > 1,
        "command executable must be an absolute guest path"
    );
    Ok(())
}

pub(crate) fn ensure_user(user: Option<&str>) -> anyhow::Result<()> {
    if let Some(user) = user {
        firemage_guest_protocol::validate_user(user)
            .map_err(|_| firemage_errors::invalid!("user: invalid guest user name or uid"))?;
    }
    Ok(())
}

pub(crate) fn ensure_cwd(cwd: Option<&str>) -> anyhow::Result<()> {
    if let Some(cwd) = cwd {
        firemage_guest_protocol::validate_cwd(cwd)
            .map_err(|error| firemage_errors::invalid!("cwd: {error}"))?;
    }
    Ok(())
}

fn is_default_sessions(value: &u32) -> bool {
    *value == DEFAULT_MAX_SESSIONS
}
fn is_default_scrollback(value: &u32) -> bool {
    *value == DEFAULT_SCROLLBACK_KIB
}
fn is_zero(value: &u64) -> bool {
    *value == 0
}
