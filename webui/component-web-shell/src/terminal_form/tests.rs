use super::{SessionRow, TerminalForm};
use serde_json::json;

fn row(name: &str, command: &str, user: &str) -> SessionRow {
    SessionRow {
        name: name.into(),
        command: command.into(),
        user: user.into(),
    }
}

#[test]
fn sessions_and_the_default_user_round_trip_through_the_form() {
    let spec = json!({"web_terminal": {"command": ["/bin/bash"], "user": "agent", "sessions": {
        "claude": {"command": ["/usr/local/bin/enter", "claude"]}, "maintenance": {"user": "root"}, "shell": {}}}});
    let form = TerminalForm::from_spec(&spec);
    assert_eq!(form.user, "agent");
    assert_eq!(
        form.sessions,
        [
            row("claude", r#"["/usr/local/bin/enter","claude"]"#, ""),
            row("maintenance", "", "root"),
            row("shell", "", ""),
        ]
    );
    let mut terminal = json!({"command": ["/bin/bash"]});
    form.apply(&mut terminal, false).unwrap();
    assert_eq!(terminal, spec["web_terminal"]);
    let mut empty = json!({"command": ["/bin/sh"]});
    TerminalForm::default().apply(&mut empty, false).unwrap();
    assert_eq!(empty, json!({"command": ["/bin/sh"]}));
}

#[test]
fn saves_refuse_blank_duplicate_or_unparsed_rows_that_drafts_keep() {
    for rows in [
        vec![row("", "", "")],
        vec![row("a", "", ""), row(" a ", "", "")],
        vec![row("a", "[/bin/sh", "")],
    ] {
        let form = TerminalForm {
            user: String::new(),
            sessions: rows,
        };
        assert!(form.apply(&mut json!({}), false).is_err(), "{form:?}");
    }
    let draft = TerminalForm {
        user: String::new(),
        sessions: vec![row("", "", ""), row("a", "[/bin/sh", "")],
    };
    let mut terminal = json!({});
    draft.apply(&mut terminal, true).unwrap();
    assert_eq!(
        terminal,
        json!({"sessions": {"a": {"command": "[/bin/sh"}}})
    );
}
