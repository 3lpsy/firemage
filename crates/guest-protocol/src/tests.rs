use super::*;

#[test]
fn frames_round_trip_and_reject_truncation_or_oversize() {
    let message = ClientMessage::Open {
        version: VERSION,
        command: vec!["/bin/sh".into(), "-i".into()],
        rows: 24,
        cols: 80,
    };
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &message).unwrap();
    assert_eq!(
        read_frame::<_, ClientMessage>(&mut bytes.as_slice()).unwrap(),
        message
    );
    assert!(read_frame::<_, ClientMessage>(&mut &bytes[..bytes.len() - 1]).is_err());
    assert!(
        read_frame::<_, ClientMessage>(&mut &((MAX_FRAME_BYTES + 1) as u32).to_be_bytes()[..])
            .is_err()
    );
}

#[test]
fn rejects_invalid_open_and_input() {
    assert!(validate_open(VERSION, &[], 24, 80).is_ok());
    assert!(validate_open(VERSION + 1, &[], 24, 80).is_err());
    assert!(validate_open(VERSION, &["/bin/sh\0".into()], 24, 80).is_err());
    assert!(validate_open(VERSION, &["".into()], 24, 80).is_err());
    assert!(validate_open(VERSION, &vec!["arg".into(); 65], 24, 80).is_err());
    assert!(validate_size(0, 80).is_err());
    assert!(validate_size(24, 1001).is_err());
    assert_eq!(
        decode_data(&encode_data(&[0, 255, 13])).unwrap(),
        vec![0, 255, 13]
    );
    assert!(decode_data("%").is_err());
    assert!(decode_data(&encode_data(&vec![0; MAX_DATA_BYTES + 1])).is_err());
}

#[test]
fn attach_round_trips_and_exit_signal_is_optional() {
    let message = ClientMessage::Attach {
        version: SESSION_VERSION,
        session: None,
        command: vec!["sh".into()],
        user: Some("app-user".into()),
        cwd: Some("/work".into()),
        rows: 24,
        cols: 80,
    };
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &message).unwrap();
    assert_eq!(
        read_frame::<_, ClientMessage>(&mut bytes.as_slice()).unwrap(),
        message
    );
    assert_eq!(
        serde_json::from_str::<ServerMessage>(r#"{"type":"exit","code":3}"#).unwrap(),
        ServerMessage::Exit {
            code: Some(3),
            signal: None
        }
    );
    let killed = ServerMessage::Exit {
        code: None,
        signal: Some(9),
    };
    let json = serde_json::to_string(&killed).unwrap();
    assert_eq!(
        serde_json::from_str::<ServerMessage>(&json).unwrap(),
        killed
    );
    assert!(
        !serde_json::to_string(&ServerMessage::Exit {
            code: Some(0),
            signal: None
        })
        .unwrap()
        .contains("signal")
    );
}

#[test]
fn attach_requires_session_version_and_a_command() {
    let command = vec!["/bin/sh".to_string()];
    assert!(validate_attach(SESSION_VERSION, &command, Some("root"), 24, 80).is_ok());
    assert!(validate_attach(VERSION, &command, None, 24, 80).is_err());
    assert!(validate_attach(SESSION_VERSION, &[], None, 24, 80).is_err());
    assert!(validate_attach(SESSION_VERSION, &command, Some("Root"), 24, 80).is_err());
    assert!(validate_attach(SESSION_VERSION, &command, None, 0, 80).is_err());
    assert!(validate_command(&[]).is_err());
}

#[test]
fn working_directories_are_absolute_and_bounded() {
    assert!(validate_cwd("/").is_ok());
    assert!(validate_cwd("/work/repo with space").is_ok());
    for cwd in ["", "work", "/a\0b", &format!("/{}", "a".repeat(4096))] {
        assert!(validate_cwd(cwd).is_err(), "{cwd:?}");
    }
    // Hosts without working directories send no field, which every helper accepts.
    let legacy =
        r#"{"type":"attach","version":2,"session":"a","command":["/bin/sh"],"rows":24,"cols":80}"#;
    assert!(matches!(
        serde_json::from_str::<ClientMessage>(legacy).unwrap(),
        ClientMessage::Attach { cwd: None, .. }
    ));
}

#[test]
fn users_are_names_or_decimal_uids() {
    for user in ["root", "app-user", "_svc", "host$", "1000", "0"] {
        assert!(validate_user(user).is_ok(), "{user}");
    }
    let long = "a".repeat(MAX_USER_BYTES + 1);
    for user in [
        "",
        "Root",
        "1user",
        "a b",
        "../x",
        "+5",
        "4294967295",
        "a\0",
        long.as_str(),
    ] {
        assert!(validate_user(user).is_err(), "{user:?}");
    }
}

#[test]
fn session_names_follow_the_pattern() {
    for name in ["work", "0", "a.b_c-d", &"a".repeat(32), "main"] {
        assert!(validate_session_name(name).is_ok(), "{name}");
    }
    for name in ["", "Work", "-x", ".x", "a b", "a/b", "é", &"a".repeat(33)] {
        assert!(validate_session_name(name).is_err(), "{name:?}");
    }
}

#[test]
fn session_frames_round_trip() {
    for message in [
        ClientMessage::Detach,
        ClientMessage::List {
            version: SESSION_VERSION,
        },
        ClientMessage::Kill {
            version: SESSION_VERSION,
            session: "work".into(),
        },
    ] {
        let json = serde_json::to_string(&message).unwrap();
        assert_eq!(
            serde_json::from_str::<ClientMessage>(&json).unwrap(),
            message
        );
    }
    let detached = r#"{"type":"detached","reason":"taken-over"}"#;
    assert_eq!(
        serde_json::from_str::<ServerMessage>(detached).unwrap(),
        ServerMessage::Detached {
            reason: DetachReason::TakenOver
        }
    );
    assert!(validate_session_version(VERSION).is_err());
}

// Worst case for B3: the largest list a helper can send (32 sessions plus `main`) with maximal
// names, users and programs whose every character needs JSON escaping.
#[test]
fn largest_session_list_fits_one_frame() {
    let entry = |index: usize| SessionInfo {
        name: format!("{index:0>32}"),
        state: SessionState::Exited,
        attached: false,
        rows: 1000,
        cols: 1000,
        started: u64::MAX,
        program: program_summary(&["\"\\".repeat(MAX_PROGRAM_BYTES)]),
        user: Some("a".repeat(MAX_USER_BYTES - 1) + "$"),
        exit: Some(SessionExit {
            code: Some(i32::MIN),
            signal: Some(i32::MIN),
        }),
    };
    let sessions: Vec<_> = (0..=MAX_SESSIONS as usize).map(entry).collect();
    sessions.iter().for_each(|entry| entry.validate().unwrap());
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &ServerMessage::Sessions { sessions }).unwrap();
}

#[test]
fn session_entries_are_validated_and_programs_summarized() {
    assert_eq!(
        program_summary(&["/bin/sh\x1b".into(), "secret".into()]),
        "/bin/sh?"
    );
    assert_eq!(program_summary(&["é".repeat(200)]).len(), 256);
    let valid = SessionInfo {
        name: "work".into(),
        state: SessionState::Running,
        attached: true,
        rows: 24,
        cols: 80,
        started: 0,
        program: "/bin/sh".into(),
        user: None,
        exit: None,
    };
    valid.validate().unwrap();
    for invalid in [
        SessionInfo {
            name: "../x".into(),
            ..valid.clone()
        },
        SessionInfo {
            program: "a\x1b".into(),
            ..valid.clone()
        },
        SessionInfo {
            rows: 0,
            ..valid.clone()
        },
        SessionInfo {
            user: Some("Root".into()),
            ..valid.clone()
        },
        SessionInfo {
            exit: Some(SessionExit {
                code: Some(0),
                signal: None,
            }),
            ..valid.clone()
        },
    ] {
        assert!(invalid.validate().is_err(), "{invalid:?}");
    }
}

#[test]
fn terminal_limits_are_bounded() {
    TerminalConfig::default().validate().unwrap();
    assert!(validate_limits(32, 992, 0).is_ok());
    assert!(validate_limits(7, 4096, MAX_DETACHED_TIMEOUT_SECS).is_ok());
    for (sessions, kib, timeout) in [
        (0, 256, 0),
        (33, 0, 0),
        (8, 4097, 0),
        (8, 4096, 0),
        (8, 256, MAX_DETACHED_TIMEOUT_SECS + 1),
    ] {
        assert!(validate_limits(sessions, kib, timeout).is_err());
    }
    let parsed: TerminalConfig = serde_json::from_str(r#"{"max_sessions":2}"#).unwrap();
    assert_eq!((parsed.max_sessions, parsed.scrollback_kib), (2, 256));
    assert!(serde_json::from_str::<TerminalConfig>(r#"{"other":1}"#).is_err());
    assert!(
        !serde_json::to_string(&parsed)
            .unwrap()
            .contains("mount_freezer")
    );
}

#[test]
fn main_config_is_omitted_unless_set() {
    let plain = serde_json::to_string(&TerminalConfig::default()).unwrap();
    assert!(!plain.contains("main"), "{plain}");
    let config = TerminalConfig {
        main: Some(MainConfig { serial: false }),
        ..Default::default()
    };
    let text = serde_json::to_string(&config).unwrap();
    assert_eq!(
        serde_json::from_str::<TerminalConfig>(&text).unwrap(),
        config
    );
    assert!(serde_json::from_str::<TerminalConfig>(r#"{"main":{"serial":true,"x":1}}"#).is_err());
    let exited = MainRequest::Exited {
        exit: SessionExit {
            code: Some(5),
            signal: None,
        },
    };
    let mut frame = Vec::new();
    write_frame(&mut frame, &exited).unwrap();
    assert_eq!(
        read_frame::<_, MainRequest>(&mut frame.as_slice()).unwrap(),
        exited
    );
}

#[test]
fn frame_decoder_yields_split_and_back_to_back_frames() {
    let mut bytes = Vec::new();
    let register = MainRequest::Register {
        program: "/bin/sh".into(),
    };
    write_frame(&mut bytes, &register).unwrap();
    write_frame(&mut bytes, &MainReply::Done).unwrap();
    let mut decoder = FrameDecoder::new(MAX_MAIN_FRAME_BYTES);
    decoder.push(&bytes[..3]);
    assert!(decoder.take_frame::<MainRequest>().unwrap().is_none());
    decoder.push(&bytes[3..]);
    assert_eq!(decoder.take_frame::<MainRequest>().unwrap(), Some(register));
    assert_eq!(
        decoder.take_frame::<MainReply>().unwrap(),
        Some(MainReply::Done)
    );
    assert!(decoder.take_frame::<MainReply>().unwrap().is_none());
    let mut oversize = FrameDecoder::new(8);
    oversize.push(&9u32.to_be_bytes());
    assert!(oversize.take_frame::<MainReply>().is_err());
    let old = r#"{"type":"register","command":["/bin/sh"]}"#;
    assert!(serde_json::from_str::<MainRequest>(old).is_err());
    assert!(is_valid_program("/bin/sh") && !is_valid_program("") && !is_valid_program("a\nb"));
}

#[test]
fn modes_follow_split_sequences_and_the_alternate_screen() {
    let mut modes = TerminalModes::default();
    modes.scan(0, b"prompt$ \x1b[?20");
    modes.scan(13, b"04h\x1b[?1");
    assert!(!modes.is_alternate());
    modes.scan(20, b"049h\x1b[?1000;1006h\x1b[?25l");
    assert_eq!(modes.alternate_entry(), Some(16));
    assert_eq!(
        String::from_utf8(modes.restore()).unwrap(),
        "\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[?2004h"
    );
    // A second entry keeps the first offset; leaving clears it.
    modes.scan(100, b"\x1b[?47h");
    assert_eq!(modes.alternate_entry(), Some(16));
    modes.scan(200, b"\x1b[?1049l\x1b[1049h\x1b[?1049\x1b[h");
    assert!(!modes.is_alternate());
    modes.scan(300, b"\x1b[>1049h\x1b[?1 049h");
    assert!(!modes.is_alternate());
    // RIS (`reset`, `tput reset`) leaves the alternate screen and clears every tracked mode,
    // even when split from its ESC.
    modes.scan(400, b"\x1b[?1049h\x1b[?2004h\x1b");
    modes.scan(415, b"c");
    assert!(!modes.is_alternate());
    assert!(modes.restore().is_empty());
}

#[test]
fn volumes_have_label_names_and_disjoint_normalized_paths() {
    let volume = |name: &str, path: &str| GuestVolume {
        name: name.into(),
        guest_path: path.into(),
    };
    for name in ["cache", "a", "agent_cache", "x0123456789abcde"] {
        validate_volume_name(name).unwrap();
    }
    for name in [
        "",
        "Cache",
        "0cache",
        "agent-cache",
        "x0123456789abcdef",
        "rootfs",
        "firemage_x",
    ] {
        assert!(validate_volume_name(name).is_err(), "{name}");
    }
    for path in ["/cache", "/var/lib/cache", "/home/u/.cache"] {
        validate_volume_path(path).unwrap();
    }
    for path in [
        "/",
        "cache",
        "/cache/",
        "/a//b",
        "/a/../b",
        "/a/./b",
        "/proc",
        "/dev/x",
        "/run/x",
        "/firemage",
        "/firemage/input",
        "/a\nb",
    ] {
        assert!(validate_volume_path(path).is_err(), "{path}");
    }
    validate_volume_path("/firemagex").unwrap();
    validate_volumes(&[volume("one", "/a/b"), volume("two", "/a/bc")]).unwrap();
    assert!(validate_volumes(&[volume("one", "/a"), volume("one", "/b")]).is_err());
    assert!(validate_volumes(&[volume("one", "/a"), volume("two", "/a/b")]).is_err());
    assert!(validate_volumes(&[volume("one", "/a/b"), volume("two", "/a")]).is_err());
    let many = (0..9)
        .map(|index| volume(&format!("v{index}"), &format!("/v{index}")))
        .collect::<Vec<_>>();
    assert!(validate_volumes(&many).is_err());
    assert!(is_within("/work/cache", "/work//") && !is_within("/workspace", "/work"));
}

#[test]
fn terminal_payloads_and_argv_never_print() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let messages = [
        format!(
            "{:?}",
            ClientMessage::Open {
                version: VERSION,
                command: vec!["/bin/sh".into(), SENTINEL.into()],
                rows: 24,
                cols: 80,
            }
        ),
        format!(
            "{:?}",
            ClientMessage::Attach {
                version: SESSION_VERSION,
                session: None,
                command: vec![SENTINEL.into()],
                user: None,
                cwd: None,
                rows: 24,
                cols: 80,
            }
        ),
        format!(
            "{:?}",
            ClientMessage::Input {
                data: SENTINEL.into()
            }
        ),
        format!(
            "{:?}",
            ServerMessage::Output {
                data: SENTINEL.into()
            }
        ),
    ];
    for printed in messages {
        assert!(!printed.contains(SENTINEL), "{printed}");
    }
}
