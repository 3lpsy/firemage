use crate::validate::{invalid, validate_session_name, validate_size, validate_user};
use serde::{Deserialize, Serialize};
use std::io;

/// `command[0]` is shown at most this long; the rest of argv may carry secrets.
pub const MAX_PROGRAM_BYTES: usize = 256;
/// Guest error text for an unknown session name; hosts answer 404.
pub const NO_SUCH_SESSION: &str = "no such session";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DetachReason {
    /// The client sent `Detach` (detach keys).
    Requested,
    /// A newer attach took the session over.
    TakenOver,
    /// The client fell behind the scrollback ring and lost output.
    Slow,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SessionState {
    Running,
    Exited,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionExit {
    pub code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
}

/// One named session as `List` reports it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionInfo {
    pub name: String,
    pub state: SessionState,
    pub attached: bool,
    pub rows: u16,
    pub cols: u16,
    /// Guest wall-clock seconds since the epoch; stale after a restore until the guest syncs.
    pub started: u64,
    /// `command[0]` with controls replaced, at most `MAX_PROGRAM_BYTES`.
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<SessionExit>,
}

impl SessionInfo {
    /// Hosts check every field of an untrusted guest reply before using it.
    pub fn validate(&self) -> io::Result<()> {
        validate_session_name(&self.name)?;
        validate_size(self.rows, self.cols)?;
        if let Some(user) = &self.user {
            validate_user(user)?;
        }
        if !is_valid_program(&self.program)
            || (self.state == SessionState::Running) != self.exit.is_none()
        {
            return Err(invalid("invalid guest session entry"));
        }
        Ok(())
    }
}

/// Whether `program` has the shape `program_summary` produces.
pub fn is_valid_program(program: &str) -> bool {
    !program.is_empty()
        && program.len() <= MAX_PROGRAM_BYTES
        && !program.chars().any(char::is_control)
}

/// The listing form of an argv: its program, controls replaced, cut at a char boundary.
pub fn program_summary(command: &[String]) -> String {
    let program = command.first().map_or("/bin/sh", String::as_str);
    let mut summary = String::new();
    for c in program.chars() {
        let c = if c.is_control() { '?' } else { c };
        if summary.len() + c.len_utf8() > MAX_PROGRAM_BYTES {
            break;
        }
        summary.push(c);
    }
    if summary.is_empty() {
        summary.push('?');
    }
    summary
}
