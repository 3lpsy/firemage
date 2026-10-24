use super::*;

#[path = "tests/mount_control_tests.rs"]
mod mount_control_tests;

#[path = "tests/credential_tests.rs"]
mod credential_tests;

#[test]
fn boot_and_live_decode_reject_unnegotiated_ordered_ignore_bindings() {
    let binding: Binding = serde_json::from_value(serde_json::json!({
        "generation":1, "config":{
            "attachment":{"mount_id":"project","guest_path":"/workspace"},
            "limits":firemage_mount_types::Limits::default(),
            "ignore":["ios/build","!ios/build/device-testing.zip"],
            "ordered_ignores":true
        }
    }))
    .unwrap();
    let boot = Config {
        mounts: vec![binding.clone()],
        ..Default::default()
    };
    let live = Request {
        version: VERSION,
        request_id: "filter-update".into(),
        expected_generation: 0,
        generation: 1,
        command: Command::ReplaceMounts {
            bindings: vec![binding],
        },
    };
    boot.ensure_valid().unwrap();
    live.ensure_valid().unwrap();
    let mut boot = serde_json::to_value(boot).unwrap();
    let mut live = serde_json::to_value(live).unwrap();
    assert!(serde_json::from_value::<Config>(boot.clone()).is_ok());
    assert!(serde_json::from_value::<Request>(live.clone()).is_ok());
    boot["mounts"][0]["config"]
        .as_object_mut()
        .unwrap()
        .remove("ordered_ignores");
    live["command"]["bindings"][0]["config"]
        .as_object_mut()
        .unwrap()
        .remove("ordered_ignores");
    assert!(decode::<Config>(&serde_json::to_vec(&boot).unwrap()).is_err());
    assert!(decode::<Request>(&serde_json::to_vec(&live).unwrap()).is_err());
}

#[test]
fn boot_and_live_commands_reject_reserved_or_nested_mount_roots() {
    let binding = |id: &str, path: &str| Binding {
        generation: 1,
        config: firemage_mount_types::GuestAttachmentConfig {
            include: firemage_mount_types::default_include_patterns(),
            attachment: firemage_mount_types::AttachmentDefinition {
                mount_id: id.into(),
                guest_path: path.into(),
                direction: Default::default(),
                read_only: false,
                startup: Default::default(),
                permissions: Default::default(),
            },
            limits: Default::default(),
            ignore: vec![],
        },
    };
    for mounts in [
        vec![binding("one", "/run/private")],
        vec![
            binding("one", "/workspace"),
            binding("two", "/workspace/nested"),
        ],
    ] {
        assert!(
            Config {
                mounts: mounts.clone(),
                ..Default::default()
            }
            .ensure_valid()
            .is_err()
        );
        assert!(
            Request {
                version: VERSION,
                request_id: "unsafe-root".into(),
                expected_generation: 0,
                generation: 1,
                command: Command::ReplaceMounts { bindings: mounts }
            }
            .ensure_valid()
            .is_err()
        );
    }
}

#[test]
fn bounded_frames_reject_declared_oversize_before_reading_body() {
    let bytes = (MAX_FRAME_BYTES as u32 + 1).to_be_bytes();
    assert!(read_frame::<Request>(&mut bytes.as_slice()).is_err());
    assert!(decode::<Request>(br#"{"version":1,"request_id":"id","expected_generation":0,"generation":1,"command":{"command":"freeze","unknown":true}}"#).is_err());
}

#[test]
fn request_roundtrip_and_boot_use_same_aggregate_limit() {
    let request = Request {
        version: VERSION,
        request_id: "request-1".into(),
        expected_generation: 0,
        generation: 1,
        command: Command::ReplaceMounts { bindings: vec![] },
    };
    request.ensure_valid().unwrap();
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &request).unwrap();
    let decoded: Request = read_frame(&mut bytes.as_slice()).unwrap();
    assert_eq!(decoded.request_id, request.request_id);
    let mut invalid = request;
    invalid.request_id = "x".repeat(MAX_FRAME_BYTES);
    assert!(invalid.ensure_valid().is_err());
    assert!(encode(&invalid).is_err());
}

#[test]
fn individually_valid_bindings_cannot_exceed_the_aggregate_control_budget() {
    let bindings = (0..16)
        .map(|index| Binding {
            generation: 1,
            config: firemage_mount_types::GuestAttachmentConfig {
                include: firemage_mount_types::default_include_patterns(),
                attachment: firemage_mount_types::AttachmentDefinition {
                    mount_id: format!("mount-{index}"),
                    guest_path: format!("/mount-{index}"),
                    direction: Default::default(),
                    read_only: false,
                    startup: Default::default(),
                    permissions: Default::default(),
                },
                limits: Default::default(),
                ignore: vec!["a".repeat(200); 100],
            },
        })
        .collect::<Vec<_>>();
    for binding in &bindings {
        crate::validate::bindings(std::slice::from_ref(binding)).unwrap();
    }
    let config = Config {
        mounts: bindings.clone(),
        ..Default::default()
    };
    assert!(config.ensure_valid().is_err());
    let request = Request {
        version: VERSION,
        request_id: "aggregate".into(),
        expected_generation: 0,
        generation: 1,
        command: Command::ReplaceMounts { bindings },
    };
    assert!(request.ensure_valid().is_err());
}

#[test]
fn usb_tokens_are_fixed_size_and_redacted() {
    let token = UsbToken::try_from("aF".repeat(32)).unwrap();
    assert_eq!(format!("{token:?}"), "UsbToken([redacted])");
    let encoded = serde_json::to_string(&token).unwrap();
    assert_eq!(encoded, format!("\"{}\"", "af".repeat(32)));
    let decoded = serde_json::from_str::<UsbToken>(&encoded).unwrap();
    assert!(token.is_equal(&decoded));
    assert!(!token.is_equal(&UsbToken::try_from("aa".repeat(32)).unwrap()));
    for invalid in [
        "a".repeat(63),
        "a".repeat(65),
        "gg".repeat(32),
        "é".repeat(32),
    ] {
        assert!(UsbToken::try_from(invalid).is_err());
    }
}

#[test]
fn usb_status_rejects_duplicate_slots_and_unbounded_responses() {
    let attachment = UsbAttachmentStatus {
        attachment: uuid::Uuid::from_u128(1),
        generation: 1,
        port: 0,
        state: UsbAttachmentState::Prepared,
        error: None,
    };
    let mut status = UsbStatus {
        version: USB_VERSION,
        available: true,
        reason: None,
        max_devices: MAX_USB_ATTACHMENTS as u32,
        attachments: vec![attachment.clone()],
    };
    status.ensure_valid().unwrap();
    status.attachments.push(attachment);
    assert!(status.ensure_valid().is_err());
    status.attachments[1].attachment = uuid::Uuid::from_u128(2);
    assert!(status.ensure_valid().is_err());
    status.attachments[1].port = 1;
    status.ensure_valid().unwrap();
    status.attachments[1].error = Some("x".repeat(1025));
    assert!(status.ensure_valid().is_err());
    status.attachments[1].error = Some("\u{1b}[2J".into());
    assert!(status.ensure_valid().is_err());
    status.attachments.clear();
    status.reason = Some("line\nfeed".into());
    assert!(status.ensure_valid().is_err());
    status.reason = None;
    status.max_devices = MAX_USB_ATTACHMENTS as u32 + 1;
    assert!(status.ensure_valid().is_err());
}

#[test]
fn usb_handshake_requires_current_protocol_and_nonzero_identity() {
    assert!(
        UsbDataReady {
            version: USB_VERSION
        }
        .ensure_valid()
        .is_ok()
    );
    assert!(
        UsbDataReady {
            version: USB_VERSION + 1
        }
        .ensure_valid()
        .is_err()
    );
    let mut hello = UsbDataHello {
        version: USB_VERSION,
        attachment: uuid::Uuid::from_u128(1),
        generation: 1,
        token: UsbToken::try_from("aa".repeat(32)).unwrap(),
    };
    hello.ensure_valid().unwrap();
    hello.version += 1;
    assert!(hello.ensure_valid().is_err());
    hello.version = USB_VERSION;
    hello.attachment = uuid::Uuid::nil();
    assert!(hello.ensure_valid().is_err());
    hello.attachment = uuid::Uuid::from_u128(1);
    hello.generation = 0;
    assert!(hello.ensure_valid().is_err());
}

#[test]
fn usb_commands_keep_lease_generation_separate_and_reject_unknown_fields() {
    let request = Request {
        version: VERSION,
        request_id: "usb-prepare".into(),
        expected_generation: 3,
        generation: 3,
        command: Command::UsbPrepare(UsbPrepare {
            attachment: uuid::Uuid::from_u128(1),
            generation: 8,
            devid: 0x10002,
            speed: UsbSpeed::SuperPlus,
            token: UsbToken::try_from("ab".repeat(32)).unwrap(),
        }),
    };
    request.ensure_valid().unwrap();
    let mut json = serde_json::to_value(&request).unwrap();
    let decoded: Request = serde_json::from_value(json.clone()).unwrap();
    let Command::UsbPrepare(prepare) = decoded.command else {
        panic!("unexpected command");
    };
    assert_eq!(prepare.generation, 8);
    assert_eq!(decoded.generation, 3);
    json["command"]["unexpected"] = true.into();
    assert!(serde_json::from_value::<Request>(json).is_err());
    let mut stale = request;
    stale.generation = 8;
    assert!(stale.ensure_valid().is_err());
    assert!(
        serde_json::from_str::<Command>(r#"{"command":"usb_status","unexpected":true}"#).is_err()
    );
}

#[test]
fn ordinary_control_responses_remain_compatible_with_strict_older_helpers() {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyResponse {
        version: u32,
        request_id: String,
        status: Status,
        error: Option<String>,
    }
    let response = Response {
        version: VERSION,
        request_id: "old-client".into(),
        status: Status::default(),
        error: None,
        usb: None,
        mount_capabilities: None,
        mount_progress: None,
        shutdown: None,
    };
    let bytes = encode(&response).unwrap();
    let old: LegacyResponse = decode(&bytes).unwrap();
    assert_eq!(
        (
            old.version,
            old.request_id.as_str(),
            old.status.generation,
            old.error
        ),
        (VERSION, "old-client", 0, None)
    );
    let new: Response = decode(&bytes).unwrap();
    assert!(new.usb.is_none());
    assert!(new.shutdown.is_none());
}

#[test]
fn shutdown_commands_are_strict_and_do_not_change_control_generation() {
    for command in ["shutdown_capabilities", "shutdown"] {
        let bytes = format!(
            r#"{{"version":1,"request_id":"shutdown-test","expected_generation":7,"generation":7,"command":{{"command":"{command}"}}}}"#
        );
        let mut request: Request = decode(bytes.as_bytes()).unwrap();
        request.ensure_valid().unwrap();
        assert!(request.command.is_generation_neutral());
        assert_eq!(
            request.command.is_read_only(),
            command == "shutdown_capabilities"
        );
        request.generation = 8;
        assert!(request.ensure_valid().is_err());
        let invalid = format!(r#"{{"command":"{command}","signal":9}}"#);
        assert!(decode::<Command>(invalid.as_bytes()).is_err());
    }
}

#[test]
fn hardware_environment_is_strict_and_generation_neutral() {
    let decoded: Request = decode(br#"{"version":1,"request_id":"env","expected_generation":3,"generation":3,"command":{"command":"hardware_environment","values":{"USBMUXD_SOCKET_ADDRESS":"tcp://gateway.firemage.internal:20001","DBUS_SYSTEM_BUS_ADDRESS":null}}}"#).unwrap();
    decoded.ensure_valid().unwrap();
    assert!(decoded.command.is_generation_neutral() && !decoded.command.is_read_only());
    let Command::HardwareEnvironment { values } = &decoded.command else {
        panic!("unexpected command");
    };
    assert_eq!(values["DBUS_SYSTEM_BUS_ADDRESS"], None);
    let bytes = encode(&decoded).unwrap();
    assert!(
        String::from_utf8(bytes)
            .unwrap()
            .contains(r#""DBUS_SYSTEM_BUS_ADDRESS":null"#)
    );
    assert!(
        serde_json::from_str::<Command>(
            r#"{"command":"hardware_environment","values":{},"extra":1}"#
        )
        .is_err()
    );
    let request = |name: &str, value: Option<&str>, generation: u64| Request {
        version: VERSION,
        request_id: "env".into(),
        expected_generation: 3,
        generation,
        command: Command::HardwareEnvironment {
            values: [(name.to_owned(), value.map(str::to_owned))].into(),
        },
    };
    request("DBUS_SYSTEM_BUS_ADDRESS", Some("tcp:host=g,port=1"), 3)
        .ensure_valid()
        .unwrap();
    let long = "x".repeat(257);
    for (name, value, generation) in [
        ("PATH", Some("/bin"), 3),
        ("LD_PRELOAD", None, 3),
        ("USBMUXD_SOCKET_ADDRESS", Some(""), 3),
        ("USBMUXD_SOCKET_ADDRESS", Some("tcp://a b"), 3),
        ("USBMUXD_SOCKET_ADDRESS", Some("x'y"), 3),
        ("USBMUXD_SOCKET_ADDRESS", Some("x\\y"), 3),
        ("USBMUXD_SOCKET_ADDRESS", Some(long.as_str()), 3),
        ("USBMUXD_SOCKET_ADDRESS", Some("tcp://g:1"), 4),
    ] {
        assert!(
            request(name, value, generation).ensure_valid().is_err(),
            "{name} {value:?} {generation}"
        );
    }
}

#[test]
fn usb_tokens_never_print() {
    let token = UsbToken::try_from("0123456789abcdef".repeat(4)).unwrap();
    assert!(!format!("{token:?}").contains("0123456789abcdef"));
}
