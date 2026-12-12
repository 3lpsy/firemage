use crate::{
    SessionSource, ShellSession, ShellSessionDefinition, ShellSessionExit, ShellSessionState,
    WebTerminal,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ShellListingState {
    Running,
    Exited,
    /// Configured by the VM or added to it, and created on its first attach.
    NotStarted,
}

/// A row of `vm session list`: a guest session, or a defined one that has not started.
/// Rows that have not started carry no size or start time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShellSessionListing {
    pub name: String,
    pub state: ShellListingState,
    /// Defined in `web_terminal.sessions`; a removed entry's running session lists `false`.
    pub configured: bool,
    /// Added on the running VM and deletable there; never set together with `configured`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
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
    /// The definition's working directory; the guest does not report one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ShellSessionExit>,
}

/// Merges the guest's sessions with the configured and added ones: `main` first, then by name.
pub fn session_listing(
    terminal: Option<&WebTerminal>,
    added: &[ShellSessionDefinition],
    live: &[ShellSession],
) -> Vec<ShellSessionListing> {
    let definitions = terminal.map_or_else(Vec::new, |terminal| terminal.definitions(added));
    let defined = |name: &str| definitions.iter().find(|(_, session)| session.name == name);
    let mut rows: Vec<_> = live
        .iter()
        .map(|session| {
            let definition = defined(&session.name);
            ShellSessionListing {
                name: session.name.clone(),
                state: match session.state {
                    ShellSessionState::Running => ShellListingState::Running,
                    ShellSessionState::Exited => ShellListingState::Exited,
                },
                configured: definition
                    .is_some_and(|(source, _)| *source == SessionSource::Configured),
                added: definition.is_some_and(|(source, _)| *source == SessionSource::Added),
                attached: session.attached,
                rows: Some(session.rows),
                cols: Some(session.cols),
                started: Some(session.started),
                program: session.program.clone(),
                user: session.user.clone(),
                cwd: definition.and_then(|(_, definition)| definition.cwd.clone()),
                exit: session.exit,
            }
        })
        .collect();
    for (source, session) in &definitions {
        if live.iter().any(|row| row.name == session.name) {
            continue;
        }
        rows.push(ShellSessionListing {
            name: session.name.clone(),
            state: ShellListingState::NotStarted,
            configured: *source == SessionSource::Configured,
            added: *source == SessionSource::Added,
            attached: false,
            rows: None,
            cols: None,
            started: None,
            program: firemage_guest_protocol::program_summary(&session.command),
            user: session.user.clone(),
            cwd: session.cwd.clone(),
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
mod tests;
