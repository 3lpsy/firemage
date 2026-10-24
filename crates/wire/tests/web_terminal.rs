use firemage_wire::{VmSpec, WebTerminal};

#[test]
fn web_terminal_defaults_and_managed_scope() {
    let mut spec: VmSpec =
        serde_json::from_value(serde_json::json!({"name":"shell","web_terminal":{}})).unwrap();
    assert_eq!(
        spec.web_terminal.as_ref().unwrap().command,
        ["/bin/sh", "-i"]
    );
    spec.validate().unwrap();
    spec.socket = Some("/tmp/external.sock".into());
    spec.security.mode = firemage_wire::IsolationMode::External;
    assert!(spec.validate().is_err());
    let old: VmSpec = serde_json::from_value(serde_json::json!({"name":"old"})).unwrap();
    assert!(old.web_terminal.is_none());
    assert!(
        serde_json::to_value(old)
            .unwrap()
            .get("web_terminal")
            .is_none()
    );
}
#[test]
fn shell_command_is_bounded_and_absolute() {
    for command in [
        vec![],
        vec!["sh".into()],
        vec!["/bin/sh\0".into()],
        vec!["/bin/sh".into(), "a".repeat(4097)],
    ] {
        let terminal = WebTerminal {
            command,
            ..Default::default()
        };
        assert!(terminal.validate().is_err());
    }
    WebTerminal {
        command: vec!["/bin/bash".into(), "--noprofile".into(), "-i".into()],
        ..Default::default()
    }
    .validate()
    .unwrap();
}

#[test]
fn session_limits_default_bound_and_stay_out_of_old_json() {
    let old: WebTerminal = serde_json::from_str(r#"{"command":["/bin/sh"]}"#).unwrap();
    assert_eq!((old.max_sessions, old.scrollback_kib), (8, 256));
    assert_eq!(old.detached_timeout_secs, 0);
    assert_eq!(
        serde_json::to_string(&old).unwrap(),
        r#"{"command":["/bin/sh"]}"#
    );
    let custom: WebTerminal = serde_json::from_str(
        r#"{"command":["/bin/sh"],"max_sessions":4,"scrollback_kib":1024,"detached_timeout_secs":60}"#,
    )
    .unwrap();
    custom.validate().unwrap();
    assert!(
        serde_json::to_string(&custom)
            .unwrap()
            .contains("detached_timeout_secs")
    );
    assert!(custom.config(true, None).mount_freezer);
    for (sessions, kib, timeout) in [(0, 256, 0), (33, 0, 0), (8, 4097, 0), (32, 1024, 0)] {
        let terminal = WebTerminal {
            max_sessions: sessions,
            scrollback_kib: kib,
            detached_timeout_secs: timeout,
            ..Default::default()
        };
        let error = terminal.validate().unwrap_err().to_string();
        assert!(error.starts_with("web_terminal:"), "{error}");
    }
}

#[test]
fn configured_sessions_and_user_validate_and_stay_out_of_old_json() {
    let json = serde_json::json!({
        "command": ["/bin/bash", "-i"], "user": "agent", "max_sessions": 2,
        "sessions": {"claude": {"command": ["/usr/local/bin/claude"]}, "shell": {}}
    });
    let terminal: WebTerminal = serde_json::from_value(json.clone()).unwrap();
    terminal.validate().unwrap();
    assert_eq!(serde_json::to_value(&terminal).unwrap(), json);
    let plain: WebTerminal = serde_json::from_str(r#"{"command":["/bin/sh"]}"#).unwrap();
    assert!(plain.user.is_none() && plain.sessions.is_empty());
    let unknown = r#"{"sessions":{"a":{"cmd":["/bin/sh"]}}}"#;
    assert!(serde_json::from_str::<WebTerminal>(unknown).is_err());
    for (bad, field) in [
        (r#"{"user":"Root"}"#, "web_terminal.user"),
        (r#"{"sessions":{"main":{}}}"#, "web_terminal.sessions"),
        (r#"{"sessions":{"Work":{}}}"#, "web_terminal.sessions"),
        (
            r#"{"sessions":{"a":{"command":["sh"]}}}"#,
            "web_terminal.sessions.a.command",
        ),
        (
            r#"{"sessions":{"a":{"user":"../x"}}}"#,
            "web_terminal.sessions.a.user",
        ),
        (
            r#"{"max_sessions":1,"sessions":{"a":{},"b":{}}}"#,
            "max_sessions (1)",
        ),
    ] {
        let terminal: WebTerminal = serde_json::from_str(bad).unwrap();
        let error = terminal.validate().unwrap_err().to_string();
        assert!(error.contains(field), "{bad}: {error}");
    }
}

#[test]
fn snapshots_compare_only_terminal_presence_and_limits() {
    let saved = WebTerminal::default();
    let mut edited = saved.clone();
    edited.command = vec!["/bin/bash".into()];
    edited.user = Some("agent".into());
    edited.sessions.insert("claude".into(), Default::default());
    firemage_wire::ensure_same_terminal_limits(Some(&saved), Some(&edited)).unwrap();
    let limited = WebTerminal {
        max_sessions: 4,
        ..saved.clone()
    };
    for target in [Some(&limited), None] {
        assert!(firemage_wire::ensure_same_terminal_limits(Some(&saved), target).is_err());
    }
}
