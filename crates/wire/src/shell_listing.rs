use crate::{ShellSession, ShellSessionExit, ShellSessionState, WebTerminal};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ShellListingState {
    Running,
    Exited,
    /// Configured by the VM and created on its first attach.
    NotStarted,
}

/// A row of `vm session list`: a guest session, or a configured one that has not started.
/// Rows that have not started carry no size or start time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShellSessionListing {
    pub name: String,
    pub state: ShellListingState,
    /// Defined in `web_terminal.sessions`; a removed entry's running session lists `false`.
    pub configured: bool,
    pub attached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ShellSessionExit>,
}

/// Merges the guest's sessions with the configured ones: `main` first, then by name.
pub fn session_listing(
    terminal: Option<&WebTerminal>,
    live: &[ShellSession],
) -> Vec<ShellSessionListing> {
    let is_configured = |name: &str| terminal.is_some_and(|t| t.sessions.contains_key(name));
    let mut rows: Vec<_> = live
        .iter()
        .map(|session| ShellSessionListing {
            name: session.name.clone(),
            state: match session.state {
                ShellSessionState::Running => ShellListingState::Running,
                ShellSessionState::Exited => ShellListingState::Exited,
            },
            configured: is_configured(&session.name),
            attached: session.attached,
            rows: Some(session.rows),
            cols: Some(session.cols),
            started: Some(session.started),
            program: session.program.clone(),
            user: session.user.clone(),
            exit: session.exit,
        })
        .collect();
    let configured = terminal.into_iter().flat_map(|terminal| {
        terminal
            .sessions
            .iter()
            .map(move |(name, session)| (name, terminal.configured(session)))
    });
    for (name, (command, user)) in configured {
        if live.iter().any(|session| session.name == *name) {
            continue;
        }
        rows.push(ShellSessionListing {
            name: name.clone(),
            state: ShellListingState::NotStarted,
            configured: true,
            attached: false,
            rows: None,
            cols: None,
            started: None,
            program: firemage_guest_protocol::program_summary(&command),
            user,
            exit: None,
        });
    }
    rows.sort_by(|a, b| order(a).cmp(&order(b)));
    rows
}

fn order(row: &ShellSessionListing) -> (bool, &str) {
    (
        row.name != firemage_guest_protocol::RESERVED_SESSION,
        &row.name,
    )
}

#[cfg(test)]
#[path = "tests/shell_listing_tests.rs"]
mod tests;
