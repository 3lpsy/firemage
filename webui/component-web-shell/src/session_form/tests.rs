use super::{LaunchFields, definition, fields_from, name_problem, summary, templates};
use firemage_wire::{ShellSessionConfig, ShellSessionDefinition, WebTerminal};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

// Default user `agent`; `codex` is configured, `codex-api` added with its own directory.
fn terminal() -> (WebTerminal, Vec<ShellSessionDefinition>) {
    let mut terminal = WebTerminal {
        command: argv(&["/bin/bash", "-i"]),
        user: Some("agent".into()),
        ..Default::default()
    };
    let codex = ShellSessionConfig {
        command: Some(argv(&["/usr/local/bin/enter", "codex"])),
        user: Some("root".into()),
        cwd: None,
    };
    terminal.sessions.insert("codex".into(), codex);
    let added = vec![ShellSessionDefinition {
        name: "codex-api".into(),
        command: argv(&["/usr/local/bin/enter", "codex", "--search"]),
        user: None,
        cwd: Some("/work/api".into()),
    }];
    (terminal, added)
}

#[test]
fn templates_list_the_default_shell_then_configured_then_added_sessions() {
    let (terminal, added) = terminal();
    let labels: Vec<_> = templates(&terminal, &added)
        .into_iter()
        .map(|(_, label)| label)
        .collect();
    assert_eq!(
        labels,
        ["Default shell", "codex (configured)", "codex-api (added)"]
    );
}

#[test]
fn a_template_fills_program_argument_rows_cwd_and_a_non_default_user() {
    let (terminal, added) = terminal();
    let shell = fields_from(&terminal, &added, "");
    assert_eq!(
        (shell.program.as_str(), shell.args.clone()),
        ("/bin/bash", argv(&["-i"]))
    );
    assert_eq!((shell.cwd.as_str(), shell.user.as_str()), ("", ""));
    assert_eq!(fields_from(&terminal, &added, "codex").user, "root");
    let copy = fields_from(&terminal, &added, "codex-api");
    assert_eq!(copy.args, argv(&["codex", "--search"]));
    assert_eq!((copy.cwd.as_str(), copy.user.as_str()), ("/work/api", ""));
    assert_eq!(summary(&copy), "/usr/local/bin/enter codex --search");
}

#[test]
fn names_are_checked_against_the_rule_main_and_existing_sessions() {
    let (terminal, added) = terminal();
    assert_eq!(name_problem("", &terminal, &added), None);
    assert_eq!(name_problem("codex-web", &terminal, &added), None);
    for taken in ["codex", "codex-api"] {
        let problem = name_problem(taken, &terminal, &added).unwrap();
        assert!(problem.contains("already exists"), "{problem}");
    }
    assert!(name_problem("main", &terminal, &added).is_some());
    assert!(name_problem("Codex Web", &terminal, &added).is_some());
}

#[test]
fn the_definition_keeps_argv_drops_blank_rows_and_refuses_invalid_input() {
    let fields = LaunchFields {
        program: " /usr/local/bin/enter ".into(),
        args: argv(&["codex", "", "$(rm -rf /)"]),
        cwd: "/work/web".into(),
        user: " ".into(),
    };
    let session = definition("codex-web", &fields).unwrap();
    assert_eq!(
        session.command,
        argv(&["/usr/local/bin/enter", "codex", "$(rm -rf /)"])
    );
    assert_eq!(
        (session.user, session.cwd.as_deref()),
        (None, Some("/work/web"))
    );
    for broken in [
        LaunchFields {
            program: "codex".into(),
            ..fields.clone()
        },
        LaunchFields {
            cwd: "work".into(),
            ..fields.clone()
        },
        LaunchFields {
            user: "Root".into(),
            ..fields.clone()
        },
    ] {
        assert!(definition("codex-web", &broken).is_err(), "{broken:?}");
    }
    assert!(definition("Bad Name", &fields).is_err());
}
