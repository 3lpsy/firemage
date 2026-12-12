use crate::{
    ShellListingState, ShellSession, ShellSessionConfig, ShellSessionDefinition, ShellSessionState,
    WebTerminal, session_listing,
};
use serde_json::json;

fn live(name: &str) -> ShellSession {
    ShellSession {
        name: name.into(),
        state: ShellSessionState::Running,
        attached: true,
        rows: 24,
        cols: 80,
        started: 7,
        program: "/bin/sh".into(),
        user: None,
        exit: None,
    }
}

fn terminal() -> WebTerminal {
    let mut terminal = WebTerminal {
        user: Some("agent".into()),
        ..Default::default()
    };
    let codex = ShellSessionConfig {
        command: Some(vec!["/usr/local/bin/enter".into(), "codex".into()]),
        user: None,
        cwd: None,
    };
    terminal.sessions.insert("codex".into(), codex);
    terminal
        .sessions
        .insert("claude".into(), Default::default());
    terminal
}

#[test]
fn configured_sessions_merge_with_live_ones_main_first_then_by_name() {
    let rows = session_listing(
        Some(&terminal()),
        &[],
        &[live("zeta"), live("claude"), live("main")],
    );
    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["main", "claude", "codex", "zeta"]);
    let configured: Vec<_> = rows.iter().map(|row| row.configured).collect();
    assert_eq!(configured, [false, true, true, false]);
    assert_eq!(rows[1].state, ShellListingState::Running);
    // A session not started yet shows what it would run, without size or start time.
    assert_eq!(
        serde_json::to_value(&rows[2]).unwrap(),
        json!({"name":"codex","state":"not-started","configured":true,"attached":false,
               "program":"/usr/local/bin/enter","user":"agent"})
    );
}

#[test]
fn live_rows_keep_every_guest_key_and_removed_entries_are_unconfigured() {
    let mut exited = live("old");
    exited.state = ShellSessionState::Exited;
    exited.exit = Some(crate::ShellSessionExit {
        code: Some(3),
        signal: None,
    });
    let rows = session_listing(None, &[], std::slice::from_ref(&exited));
    let mut expected = serde_json::to_value(&exited).unwrap();
    expected["configured"] = json!(false);
    assert_eq!(serde_json::to_value(&rows[0]).unwrap(), expected);
    assert_eq!(rows[0].state, ShellListingState::Exited);
    assert!(session_listing(None, &[], &[]).is_empty());
}

#[test]
fn added_sessions_list_as_added_with_their_working_directory() {
    let added = [
        ShellSessionDefinition {
            name: "codex-api".into(),
            command: vec!["/usr/local/bin/enter".into(), "codex".into()],
            user: None,
            cwd: Some("/work/api".into()),
        },
        ShellSessionDefinition {
            name: "build".into(),
            command: vec!["/bin/sh".into()],
            user: Some("root".into()),
            cwd: None,
        },
    ];
    let rows = session_listing(Some(&terminal()), &added, &[live("build")]);
    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["build", "claude", "codex", "codex-api"]);
    let flags: Vec<_> = rows.iter().map(|row| (row.configured, row.added)).collect();
    assert_eq!(
        flags,
        [(false, true), (true, false), (true, false), (false, true)]
    );
    assert_eq!(rows[0].state, ShellListingState::Running);
    assert_eq!(
        serde_json::to_value(&rows[3]).unwrap(),
        json!({"name":"codex-api","state":"not-started","configured":false,"added":true,
               "attached":false,"program":"/usr/local/bin/enter","user":"agent","cwd":"/work/api"})
    );
    // Without a web terminal nothing is defined, so added rows have nothing to resolve against.
    assert!(session_listing(None, &added, &[]).is_empty());
}
