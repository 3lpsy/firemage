use crate::Target;
use firemage_wire::{
    ShellListingState, ShellSession, ShellSessionDefinition, WebTerminal, session_listing,
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabState {
    Ephemeral,
    Running {
        attached: bool,
    },
    Exited(Option<i32>),
    /// Configured, or named by the route, and created on Start.
    NotStarted,
    /// The main process has not registered with the guest helper yet.
    Starting,
}

/// One session tab and the line shown under the tab bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub target: Target,
    pub label: String,
    /// `None` for the main process, whose account belongs to the workload.
    pub user: Option<String>,
    pub program: String,
    pub state: TabState,
    /// Added on this VM, so it can be deleted here; configured sessions belong to the VM config.
    pub added: bool,
    pub cwd: Option<String>,
}

impl Tab {
    /// `name · user · state · program`, then `added` and `in CWD` when they apply.
    pub fn summary(&self) -> String {
        let state = match &self.state {
            TabState::Ephemeral => "ends on close".to_owned(),
            TabState::Running { attached: true } => "running, attached".to_owned(),
            TabState::Running { attached: false } => "running".to_owned(),
            TabState::Exited(Some(code)) => format!("exited ({code})"),
            TabState::Exited(None) => "exited".to_owned(),
            TabState::NotStarted => "not started".to_owned(),
            TabState::Starting => "starting".to_owned(),
        };
        let origin = match (self.added, &self.cwd) {
            (true, Some(cwd)) => format!("added, in {cwd}"),
            (true, None) => "added".into(),
            (false, Some(cwd)) => format!("in {cwd}"),
            (false, None) => String::new(),
        };
        [
            Some(self.label.as_str()),
            self.user.as_deref(),
            Some(&state),
            Some(&self.program),
            Some(&origin),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// Selecting a tab attaches, except to a session that has to be started first.
    pub fn is_attachable(&self) -> bool {
        !matches!(self.state, TabState::NotStarted | TabState::Starting)
    }

    /// Named sessions the guest still holds; `main` ends with the VM, not with Kill.
    pub fn is_killable(&self) -> bool {
        matches!(self.target, Target::Session(_))
            && matches!(self.state, TabState::Running { .. } | TabState::Exited(_))
    }

    /// A session just added on this page, selected to attach at once; the next listing replaces it.
    pub fn launched(name: String) -> Self {
        let target = Target::Session(name);
        let mut tab = Self::waiting(target, None, String::new());
        tab.state = TabState::Running { attached: false };
        tab.added = true;
        tab
    }

    // A tab the guest does not list: a main process still starting, or a session to start.
    fn waiting(target: Target, user: Option<String>, program: String) -> Self {
        let state = if target == Target::Main {
            TabState::Starting
        } else {
            TabState::NotStarted
        };
        Self {
            label: label(&target),
            target,
            user,
            program,
            state,
            added: false,
            cwd: None,
        }
    }
}

/// Main process first, then sessions by name, then the ephemeral shell. A selected session the
/// guest no longer lists keeps a not-started tab, so Start can create it again.
pub fn tabs(
    spec: &Value,
    added: &[ShellSessionDefinition],
    live: &[ShellSession],
    selected: &Target,
) -> Vec<Tab> {
    let terminal: Option<WebTerminal> = serde_json::from_value(spec["web_terminal"].clone()).ok();
    let default_user = terminal.as_ref().and_then(|t| t.user.clone());
    let command = terminal
        .as_ref()
        .map(|t| t.command.clone())
        .unwrap_or_default();
    let mut tabs: Vec<Tab> = session_listing(terminal.as_ref(), added, live)
        .into_iter()
        .map(|row| {
            let target = Target::from_name(Some(&row.name));
            Tab {
                label: label(&target),
                user: (target != Target::Main).then(|| user(row.user.clone())),
                program: row.program,
                state: match row.state {
                    ShellListingState::Running => TabState::Running {
                        attached: row.attached,
                    },
                    ShellListingState::Exited => TabState::Exited(row.exit.and_then(|e| e.code)),
                    ShellListingState::NotStarted => TabState::NotStarted,
                },
                added: row.added,
                cwd: row.cwd,
                target,
            }
        })
        .collect();
    let is_listed = |tabs: &[Tab], target: &Target| tabs.iter().any(|tab| tab.target == *target);
    if spec["workload"]["tty"] == true && !is_listed(&tabs, &Target::Main) {
        tabs.insert(0, Tab::waiting(Target::Main, None, String::new()));
    }
    if matches!(selected, Target::Session(_)) && !is_listed(&tabs, selected) {
        let program = firemage_guest_protocol::program_summary(&command);
        let pending = Tab::waiting(selected.clone(), Some(user(default_user.clone())), program);
        tabs.push(pending);
    }
    tabs.push(Tab {
        target: Target::Ephemeral,
        label: label(&Target::Ephemeral),
        user: Some(user(default_user)),
        program: firemage_guest_protocol::program_summary(&command),
        state: TabState::Ephemeral,
        added: false,
        cwd: None,
    });
    tabs
}

fn label(target: &Target) -> String {
    match target {
        Target::Ephemeral => "Ephemeral shell".into(),
        Target::Main => "Main process".into(),
        Target::Session(name) => name.clone(),
    }
}

fn user(user: Option<String>) -> String {
    user.unwrap_or_else(|| "root".into())
}

#[cfg(test)]
mod tests;
