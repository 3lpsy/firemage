use crate::{ShellSessionConfig, ShellSessionDefinition, WebTerminal};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn session(name: &str) -> ShellSessionDefinition {
    ShellSessionDefinition {
        name: name.into(),
        command: argv(&["/usr/local/bin/enter", "codex"]),
        user: None,
        cwd: Some("/work/api".into()),
    }
}

// Default user `agent`; `claude` is configured with only a command and a working directory.
fn terminal(max_sessions: u32) -> WebTerminal {
    let mut terminal = WebTerminal {
        command: argv(&["/bin/bash", "-i"]),
        user: Some("agent".into()),
        max_sessions,
        ..Default::default()
    };
    let claude = ShellSessionConfig {
        command: Some(argv(&["/usr/local/bin/enter", "claude"])),
        user: None,
        cwd: Some("/work".into()),
    };
    terminal.sessions.insert("claude".into(), claude);
    terminal
}

#[test]
fn definitions_need_a_session_name_an_absolute_argv_and_valid_user_and_cwd() {
    assert!(session("codex-api.2_b").validate().is_ok());
    let invalid = [
        ShellSessionDefinition {
            name: "main".into(),
            ..session("x")
        },
        session("Codex"),
        session(""),
        ShellSessionDefinition {
            command: argv(&["codex"]),
            ..session("a")
        },
        ShellSessionDefinition {
            command: vec![],
            ..session("a")
        },
        ShellSessionDefinition {
            command: argv(&["/bin/sh", "a\0b"]),
            ..session("a")
        },
        ShellSessionDefinition {
            user: Some("Root".into()),
            ..session("a")
        },
        ShellSessionDefinition {
            cwd: Some("work".into()),
            ..session("a")
        },
    ];
    for definition in invalid {
        assert!(definition.validate().is_err(), "{definition:?}");
    }
    // Unknown fields are refused, so a typo cannot silently drop a setting.
    let typo = r#"{"name":"a","command":["/bin/sh"],"pwd":"/tmp"}"#;
    assert!(serde_json::from_str::<ShellSessionDefinition>(typo).is_err());
}

#[test]
fn names_stay_unique_and_within_max_sessions() {
    let terminal = terminal(3);
    let added = [session("codex-api")];
    assert!(terminal.ensure_can_add(&session("docs"), &added).is_ok());
    let configured = terminal.ensure_can_add(&session("claude"), &added);
    assert!(configured.unwrap_err().to_string().contains("configured"));
    let duplicate = terminal.ensure_can_add(&session("codex-api"), &added);
    assert!(
        duplicate
            .unwrap_err()
            .to_string()
            .contains("already exists")
    );
    let full = [session("codex-api"), session("docs")];
    let error = terminal
        .ensure_can_add(&session("third"), &full)
        .unwrap_err();
    assert!(error.to_string().contains("at most 3"), "{error}");
}

#[test]
fn templates_copy_the_resolved_launch_under_the_new_name() {
    let terminal = terminal(8);
    let added = [session("codex-api")];
    let shell = terminal.template("scratch", None, &added).unwrap();
    assert_eq!(
        (
            shell.name.as_str(),
            &shell.command,
            shell.user.as_deref(),
            &shell.cwd
        ),
        ("scratch", &terminal.command, Some("agent"), &None)
    );
    let claude = terminal
        .template("claude-docs", Some("claude"), &added)
        .unwrap();
    assert_eq!(claude.command, argv(&["/usr/local/bin/enter", "claude"]));
    assert_eq!(claude.user.as_deref(), Some("agent"));
    assert_eq!(claude.cwd.as_deref(), Some("/work"));
    let copy = terminal
        .template("codex-web", Some("codex-api"), &added)
        .unwrap();
    assert_eq!(
        (copy.name.as_str(), &copy.cwd),
        ("codex-web", &added[0].cwd)
    );
    assert!(terminal.template("x", Some("missing"), &added).is_err());
}
