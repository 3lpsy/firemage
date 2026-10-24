use crate::{Tab, TabState, Target};

/// The terminal's connection as `shell.js` reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Connection {
    /// Nothing connected yet: a session to start, or a main process still starting.
    #[default]
    Idle,
    Connecting,
    Connected,
    Disconnected,
    Failed(String),
    Exited(Option<i32>),
    /// The guest's reason: `requested`, `taken-over` or `slow`.
    Detached(String),
}

/// The one connection control; Start, Reattach and Reconnect all open a new connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Disconnect,
    Detach,
    Reconnect,
    Reattach,
    Start,
}

impl Verb {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disconnect => "Disconnect",
            Self::Detach => "Detach",
            Self::Reconnect => "Reconnect",
            Self::Reattach => "Reattach",
            Self::Start => "Start",
        }
    }

    pub fn is_connect(self) -> bool {
        matches!(self, Self::Reconnect | Self::Reattach | Self::Start)
    }
}

impl Connection {
    pub fn from_event(state: &str, detail: &str) -> Self {
        match state {
            "connecting" => Self::Connecting,
            "connected" => Self::Connected,
            "failed" => Self::Failed(detail.into()),
            "exited" => Self::Exited(detail.parse().ok()),
            "detached" => Self::Detached(detail.into()),
            _ => Self::Disconnected,
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }

    /// The `data-state` value and the status text.
    pub fn status(&self, tab: &Tab) -> (&'static str, String) {
        let persistent = tab.target.is_persistent();
        match self {
            Self::Idle if tab.state == TabState::Starting => ("idle", "Starting".into()),
            Self::Idle if tab.state == TabState::NotStarted => ("idle", "Not started".into()),
            Self::Idle => ("idle", String::new()),
            Self::Connecting => ("connecting", "Connecting…".into()),
            Self::Connected if persistent => ("connected", "Attached".into()),
            Self::Connected => ("connected", "Connected".into()),
            // Another client or lost output ended this attachment; the session keeps running.
            Self::Detached(reason) if reason == "taken-over" => {
                ("interrupted", "Taken over by another client".into())
            }
            Self::Detached(reason) if reason == "slow" => {
                ("interrupted", "Fell behind the session's output".into())
            }
            Self::Disconnected | Self::Detached(_) if persistent => {
                ("disconnected", "Detached".into())
            }
            Self::Disconnected | Self::Detached(_) => ("disconnected", "Disconnected".into()),
            Self::Failed(_) => ("failed", "Connection failed".into()),
            Self::Exited(code) => ("exited", exited(&tab.target, *code)),
        }
    }

    pub fn verb(&self, tab: &Tab) -> Option<Verb> {
        let target = &tab.target;
        Some(match self {
            Self::Connecting | Self::Connected if target.is_persistent() => Verb::Detach,
            Self::Connecting | Self::Connected => Verb::Disconnect,
            _ if tab.state == TabState::Starting => return None,
            _ if *target == Target::Ephemeral => Verb::Reconnect,
            Self::Exited(_) if matches!(target, Target::Session(_)) => Verb::Start,
            _ if tab.state == TabState::NotStarted => Verb::Start,
            _ => Verb::Reattach,
        })
    }
}

fn exited(target: &Target, code: Option<i32>) -> String {
    let subject = match target {
        Target::Ephemeral => "Shell",
        Target::Session(_) => "Session",
        Target::Main => "Main process",
    };
    let status = code.map(|code| format!(" ({code})")).unwrap_or_default();
    match target {
        Target::Session(_) => format!("{subject} exited{status} and was removed"),
        _ => format!("{subject} exited{status}"),
    }
}

#[cfg(test)]
#[path = "tests/connection_tests.rs"]
mod tests;
