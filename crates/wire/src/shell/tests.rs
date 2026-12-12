use super::{ShellAttachRequest, ShellTarget};

#[test]
fn browser_body_parses_and_unset_fields_are_not_serialized() {
    let request: ShellAttachRequest = serde_json::from_str("{}").unwrap();
    assert_eq!(request, ShellAttachRequest::default());
    assert_eq!(request.size(), (24, 80));
    assert!(!request.is_override());
    assert_eq!(serde_json::to_string(&request).unwrap(), "{}");
    assert!(serde_json::from_str::<ShellAttachRequest>(r#"{"other":"x"}"#).is_err());
}

#[test]
fn validation_bounds_command_user_and_size() {
    let valid = ShellAttachRequest {
        command: Some(vec!["ls".into(), "-la".into()]),
        user: Some("nobody".into()),
        session: Some("work".into()),
        rows: Some(50),
        cols: Some(200),
        main: false,
    };
    valid.validate().unwrap();
    assert!(valid.is_override());
    for invalid in [
        ShellAttachRequest {
            command: Some(vec![]),
            ..Default::default()
        },
        ShellAttachRequest {
            command: Some(vec!["".into()]),
            ..Default::default()
        },
        ShellAttachRequest {
            command: Some(vec!["a".into(); 65]),
            ..Default::default()
        },
        ShellAttachRequest {
            user: Some("Root".into()),
            ..Default::default()
        },
        ShellAttachRequest {
            session: Some("main".into()),
            ..Default::default()
        },
        ShellAttachRequest {
            session: Some("Work".into()),
            ..Default::default()
        },
        ShellAttachRequest {
            rows: Some(0),
            ..Default::default()
        },
        ShellAttachRequest {
            cols: Some(1001),
            ..Default::default()
        },
    ] {
        assert!(invalid.validate().is_err(), "{invalid:?}");
    }
}

#[test]
fn a_session_is_not_an_override() {
    let request = ShellAttachRequest {
        session: Some("work".into()),
        ..Default::default()
    };
    request.validate().unwrap();
    assert!(!request.is_override());
}

#[test]
fn main_is_its_own_target_and_conflicts_with_session_command_and_user() {
    let request: ShellAttachRequest = serde_json::from_str(r#"{"main":true}"#).unwrap();
    request.validate().unwrap();
    assert_eq!(request.target(), ShellTarget::Main);
    assert_eq!(request.target().session(), Some("main"));
    assert!(!request.is_override());
    assert_eq!(serde_json::to_string(&request).unwrap(), r#"{"main":true}"#);
    for conflict in [
        r#"{"main":true,"session":"work"}"#,
        r#"{"main":true,"command":["sh"]}"#,
        r#"{"main":true,"user":"nobody"}"#,
    ] {
        let request: ShellAttachRequest = serde_json::from_str(conflict).unwrap();
        assert!(request.validate().is_err(), "{conflict}");
    }
    let named = ShellAttachRequest {
        session: Some("work".into()),
        ..Default::default()
    };
    assert_eq!(named.target(), ShellTarget::Named("work".into()));
    assert_eq!(
        ShellAttachRequest::default().target(),
        ShellTarget::Ephemeral
    );
}
