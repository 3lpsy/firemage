use super::{TabState, tabs};
use crate::Target;
use firemage_wire::{ShellSession, ShellSessionExit, ShellSessionState};
use serde_json::json;

fn live(name: &str, exit: Option<i32>) -> ShellSession {
    ShellSession {
        name: name.into(),
        state: if exit.is_some() {
            ShellSessionState::Exited
        } else {
            ShellSessionState::Running
        },
        attached: false,
        rows: 24,
        cols: 80,
        started: 1,
        program: "/bin/sh".into(),
        user: None,
        exit: exit.map(|code| ShellSessionExit {
            code: Some(code),
            signal: None,
        }),
    }
}

fn spec() -> serde_json::Value {
    json!({"web_terminal": {"command": ["/usr/local/bin/enter", "/bin/bash"], "user": "agent",
        "sessions": {"claude": {"command": ["/usr/local/bin/claude"]}, "maintenance": {"user": "root"}}}})
}

#[test]
fn configured_and_live_sessions_come_before_the_ephemeral_shell() {
    let tabs = tabs(
        &spec(),
        &[],
        &[live("claude", None), live("scratch", Some(3))],
        &Target::Ephemeral,
    );
    let labels: Vec<_> = tabs.iter().map(|tab| tab.label.as_str()).collect();
    assert_eq!(
        labels,
        ["claude", "maintenance", "scratch", "Ephemeral shell"]
    );
    assert_eq!(tabs[0].state, TabState::Running { attached: false });
    assert_eq!(
        tabs[1].summary(),
        "maintenance · root · not started · /usr/local/bin/enter"
    );
    assert_eq!(tabs[2].state, TabState::Exited(Some(3)));
    assert_eq!(
        tabs[3].summary(),
        "Ephemeral shell · agent · ends on close · /usr/local/bin/enter"
    );
    // Not-started sessions wait for Start; only sessions the guest holds can be killed.
    assert!(!tabs[1].is_attachable() && tabs[0].is_attachable() && tabs[2].is_attachable());
    assert!(tabs[0].is_killable() && tabs[2].is_killable());
    assert!(!tabs[1].is_killable() && !tabs[3].is_killable());
}

#[test]
fn main_is_first_and_waits_until_it_registers() {
    let mut spec = spec();
    spec["workload"] = json!({"tty": true});
    let waiting = tabs(&spec, &[], &[], &Target::Ephemeral);
    assert_eq!(
        (&waiting[0].target, &waiting[0].state),
        (&Target::Main, &TabState::Starting)
    );
    assert!(!waiting[0].is_attachable());
    let running = tabs(
        &spec,
        &[],
        &[live("claude", None), live("main", None)],
        &Target::Main,
    );
    assert_eq!(running[0].label, "Main process");
    assert_eq!(running[0].summary(), "Main process · running · /bin/sh");
    assert!(running[0].is_attachable() && !running[0].is_killable());
}

#[test]
fn a_selected_session_the_guest_dropped_can_start_again() {
    let selected = Target::Session("scratch".into());
    let tabs = tabs(&json!({"web_terminal": {}}), &[], &[], &selected);
    assert_eq!(tabs.len(), 2);
    assert_eq!(
        (&tabs[0].target, &tabs[0].state),
        (&selected, &TabState::NotStarted)
    );
    assert_eq!(tabs[0].summary(), "scratch · root · not started · /bin/sh");
}

#[test]
fn added_sessions_are_deletable_tabs_that_name_their_working_directory() {
    let added = [firemage_wire::ShellSessionDefinition {
        name: "codex-api".into(),
        command: vec!["/usr/local/bin/enter".into(), "codex".into()],
        user: None,
        cwd: Some("/work/api".into()),
    }];
    let tabs = tabs(
        &spec(),
        &added,
        &[live("codex-api", None)],
        &Target::Ephemeral,
    );
    let labels: Vec<_> = tabs.iter().map(|tab| tab.label.as_str()).collect();
    assert_eq!(
        labels,
        ["claude", "codex-api", "maintenance", "Ephemeral shell"]
    );
    assert!(tabs[1].added && !tabs[0].added && !tabs[3].added);
    assert_eq!(
        tabs[1].summary(),
        "codex-api · root · running · /bin/sh · added, in /work/api"
    );
}
