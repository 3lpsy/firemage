use crate::validate::invalid;
use serde::{Deserialize, Serialize};
use std::io;

pub const DEFAULT_MAX_SESSIONS: u32 = 8;
pub const MAX_SESSIONS: u32 = 32;
pub const DEFAULT_SCROLLBACK_KIB: u32 = 256;
pub const MAX_SCROLLBACK_KIB: u32 = 4096;
/// Bound on `(max_sessions + 1) * scrollback_kib`; the extra slot is the main workload's.
pub const MAX_TOTAL_SCROLLBACK_KIB: u32 = 32 * 1024;
pub const MAX_DETACHED_TIMEOUT_SECS: u64 = 30 * 24 * 3600;
/// Largest `terminal.json` the helper reads.
pub const MAX_TERMINAL_CONFIG_BYTES: u64 = 4096;

/// Session limits the helper reads from `--terminal-config`; defaults apply when it is absent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalConfig {
    /// Named and ephemeral PTYs together, exited sessions included.
    pub max_sessions: u32,
    /// Per named session.
    pub scrollback_kib: u32,
    /// 0 keeps detached sessions forever.
    pub detached_timeout_secs: u64,
    /// Named sessions join the mount freezer group so snapshot capture pauses them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mount_freezer: bool,
    /// Set with `workload.tty`: the helper accepts the main workload's PTY as session `main`.
    /// Omitted otherwise, so helpers that predate it still read the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<MainConfig>,
}

/// How the helper serves the main workload's PTY.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MainConfig {
    /// Copies the output to the serial console, dropping what the console cannot keep up with.
    pub serial: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            max_sessions: DEFAULT_MAX_SESSIONS,
            scrollback_kib: DEFAULT_SCROLLBACK_KIB,
            detached_timeout_secs: 0,
            mount_freezer: false,
            main: None,
        }
    }
}

impl TerminalConfig {
    pub fn validate(&self) -> io::Result<()> {
        validate_limits(
            self.max_sessions,
            self.scrollback_kib,
            self.detached_timeout_secs,
        )
    }
}

/// Shared by the spec (`web_terminal`) and the helper's configuration file.
pub fn validate_limits(
    max_sessions: u32,
    scrollback_kib: u32,
    detached_timeout_secs: u64,
) -> io::Result<()> {
    if !(1..=MAX_SESSIONS).contains(&max_sessions) {
        return Err(invalid("max_sessions must be between 1 and 32"));
    }
    if scrollback_kib > MAX_SCROLLBACK_KIB {
        return Err(invalid("scrollback_kib must be at most 4096"));
    }
    if (max_sessions + 1) * scrollback_kib > MAX_TOTAL_SCROLLBACK_KIB {
        return Err(invalid(
            "(max_sessions + 1) * scrollback_kib must be at most 32768 KiB",
        ));
    }
    if detached_timeout_secs > MAX_DETACHED_TIMEOUT_SECS {
        return Err(invalid("detached_timeout_secs must be at most 30 days"));
    }
    Ok(())
}
