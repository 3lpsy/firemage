use crate::{
    ShellAttachRequest, ShellLaunch, ShellSessionConfig, ShellSessionDefinition, ShellTarget,
    WebTerminal,
};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

// `agent` by default; `claude` sets only a command, `maintenance` a command and root.
fn terminal() -> WebTerminal {
    let mut terminal = WebTerminal {
        command: argv(&["/usr/local/bin/enter", "/bin/bash"]),
        user: Some("agent".into()),
        ..Default::default()
    };
    let claude = ShellSessionConfig {
        command: Some(argv(&["/usr/local/bin/enter", "claude"])),
        user: None,
        cwd: Some("/work".into()),
    };
    let maintenance = ShellSessionConfig {
        command: Some(argv(&["/bin/bash", "-i"])),
        user: Some("root".into()),
        cwd: None,
    };
    terminal.sessions.insert("claude".into(), claude);
    terminal.sessions.insert("maintenance".into(), maintenance);
    terminal.sessions.insert("shell".into(), Default::default());
    terminal
}

fn launch(terminal: &WebTerminal, request: ShellAttachRequest) -> (Vec<String>, Option<String>) {
    let launch = terminal.launch(&request, &[]).unwrap();
    (launch.command, launch.user)
}

fn named(name: &str) -> ShellAttachRequest {
    ShellAttachRequest {
        session: Some(name.into()),
        ..Default::default()
    }
}

#[test]
fn configured_sessions_use_their_own_fields_then_the_defaults() {
    let terminal = terminal();
    let agent = Some("agent".to_owned());
    let enter = argv(&["/usr/local/bin/enter", "claude"]);
    assert_eq!(launch(&terminal, named("claude")), (enter, agent.clone()));
    let root = (argv(&["/bin/bash", "-i"]), Some("root".to_owned()));
    assert_eq!(launch(&terminal, named("maintenance")), root);
    assert_eq!(
        launch(&terminal, named("shell")),
        (terminal.command.clone(), agent)
    );
}

#[test]
fn other_shells_take_the_request_then_the_defaults() {
    let terminal = terminal();
    let defaults = (terminal.command.clone(), Some("agent".to_owned()));
    assert_eq!(launch(&terminal, Default::default()), defaults);
    assert_eq!(launch(&terminal, named("scratch")), defaults);
    let overrides = |session: Option<&str>| ShellAttachRequest {
        command: Some(argv(&["htop"])),
        user: Some("nobody".into()),
        session: session.map(Into::into),
        ..Default::default()
    };
    let wanted = (argv(&["htop"]), Some("nobody".to_owned()));
    assert_eq!(launch(&terminal, overrides(None)), wanted);
    assert_eq!(launch(&terminal, overrides(Some("scratch"))), wanted);
    // Without a default user, shells stay root.
    let plain = WebTerminal::default();
    assert_eq!(launch(&plain, Default::default()).1, None);
}

#[test]
fn a_configured_session_refuses_any_override() {
    let terminal = terminal();
    for request in [
        ShellAttachRequest {
            user: Some("root".into()),
            ..named("claude")
        },
        ShellAttachRequest {
            command: Some(argv(&["/bin/sh"])),
            ..named("shell")
        },
    ] {
        let error = terminal.launch(&request, &[]).unwrap_err().to_string();
        assert!(error.contains("--session"), "{error}");
    }
}

#[test]
fn main_ignores_the_default_user_and_never_opens_a_shell() {
    let main = ShellAttachRequest {
        main: true,
        ..Default::default()
    };
    let launch = terminal().launch(&main, &[]).unwrap();
    assert_eq!((&launch.target, &launch.user), (&ShellTarget::Main, &None));
    // `main` must never fall back to `Open`, which would start an ephemeral root shell.
    assert!(launch.is_attach_needed());
}

#[test]
fn open_v1_is_kept_only_for_a_root_ephemeral_shell() {
    let needs_attach = |terminal: &WebTerminal, request: ShellAttachRequest| -> bool {
        let launch: ShellLaunch = terminal.launch(&request, &[]).unwrap();
        launch.is_attach_needed()
    };
    let plain = WebTerminal::default();
    assert!(!needs_attach(&plain, Default::default()));
    assert!(needs_attach(&plain, named("work")));
    // A default user forces `Attach` even for an ephemeral shell.
    assert!(needs_attach(&terminal(), Default::default()));
}

fn added() -> Vec<ShellSessionDefinition> {
    vec![ShellSessionDefinition {
        name: "codex-api".into(),
        command: argv(&["/usr/local/bin/enter", "codex", "--search"]),
        user: None,
        cwd: Some("/work/api".into()),
    }]
}

#[test]
fn added_sessions_run_their_definition_with_the_default_user() {
    let terminal = terminal();
    let launch = terminal.launch(&named("codex-api"), &added()).unwrap();
    assert_eq!(launch.command, added()[0].command);
    assert_eq!(launch.user.as_deref(), Some("agent"));
    assert_eq!(launch.cwd.as_deref(), Some("/work/api"));
    assert!(launch.is_attach_needed());
    let configured = terminal.launch(&named("claude"), &added()).unwrap();
    assert_eq!(configured.cwd.as_deref(), Some("/work"));
    let overridden = ShellAttachRequest {
        command: Some(argv(&["/bin/sh"])),
        ..named("codex-api")
    };
    assert!(terminal.launch(&overridden, &added()).is_err());
    // Without the row the name is an ordinary unconfigured session.
    assert_eq!(terminal.launch(&named("codex-api"), &[]).unwrap().cwd, None);
}
