use super::{AddArgs, Command, definition};
use clap::Parser;
use firemage_wire::{ShellSessionConfig, ShellSessionDefinition, WebTerminal};

fn add_args(argv: &[&str]) -> AddArgs {
    let argv = ["firemage", "vm", "session", "add"].iter().chain(argv);
    let cli = crate::test_args::Options::try_parse_from(argv).unwrap();
    let crate::test_args::Root::Vm(crate::Command::Session(Command::Add(args))) = cli.command
    else {
        panic!("expected vm session add");
    };
    args
}

// Default user `agent`; `codex` is configured with a command and a working directory.
fn terminal() -> WebTerminal {
    let mut terminal = WebTerminal {
        command: vec!["/bin/bash".into(), "-i".into()],
        user: Some("agent".into()),
        ..Default::default()
    };
    let codex = ShellSessionConfig {
        command: Some(vec!["/usr/local/bin/enter".into(), "codex".into()]),
        user: None,
        cwd: Some("/work".into()),
    };
    terminal.sessions.insert("codex".into(), codex);
    terminal
}

#[test]
fn add_copies_the_template_and_applies_each_override() {
    let args = add_args(&[
        "box",
        "codex-api",
        "--from",
        "codex",
        "--arg",
        "--search",
        "--cwd",
        "/work/api",
    ]);
    let session = definition(&args, &terminal(), &[]).unwrap();
    let expected = ShellSessionDefinition {
        name: "codex-api".into(),
        command: vec![
            "/usr/local/bin/enter".into(),
            "codex".into(),
            "--search".into(),
        ],
        user: Some("agent".into()),
        cwd: Some("/work/api".into()),
    };
    assert_eq!(session, expected);
    // `--command` replaces the argv before `--arg` appends; "" clears copied fields.
    let args = add_args(&[
        "box",
        "root",
        "--from",
        "codex",
        "--command",
        r#"["/bin/sh","-c","exec $0"]"#,
        "--arg",
        "x; rm -rf /",
        "--cwd",
        "",
        "--user",
        "",
    ]);
    let session = definition(&args, &terminal(), &[]).unwrap();
    assert_eq!(session.command, ["/bin/sh", "-c", "exec $0", "x; rm -rf /"]);
    assert_eq!((session.cwd, session.user), (None, None));
    // Without `--from` the default shell is the template.
    let shell = definition(&add_args(&["box", "scratch"]), &terminal(), &[]).unwrap();
    assert_eq!(shell.command, ["/bin/bash", "-i"]);
}

#[test]
fn add_refuses_invalid_input_before_any_request() {
    for argv in [
        &["box", "Bad Name"][..],
        &["box", "a", "--from", "missing"],
        &["box", "a", "--command", "/bin/sh -i"],
        &["box", "a", "--command", r#"["sh"]"#],
        &["box", "a", "--cwd", "relative"],
        &["box", "a", "--user", "Root"],
    ] {
        assert!(
            definition(&add_args(argv), &terminal(), &[]).is_err(),
            "{argv:?}"
        );
    }
}
