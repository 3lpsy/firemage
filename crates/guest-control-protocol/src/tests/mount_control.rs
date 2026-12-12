use crate::*;

fn request(command: Command) -> Request {
    Request {
        version: MOUNT_CONTROL_VERSION,
        request_id: "mount-control".into(),
        expected_generation: 3,
        generation: 3,
        command,
    }
}

#[test]
fn mount_commands_use_a_strict_v2_envelope_and_legacy_status_stays_v1() {
    let mut query = request(Command::MountCapabilities);
    query.ensure_valid().unwrap();
    assert!(decode::<Request>(br#"{"version":2,"request_id":"probe","expected_generation":0,"generation":0,"command":{"command":"mount_status","unexpected":true}}"#).is_err());
    query.version = VERSION;
    assert!(query.ensure_valid().is_err());
    query.command = Command::Status;
    query.ensure_valid().unwrap();
    query.version = MOUNT_CONTROL_VERSION;
    assert!(query.ensure_valid().is_err());
}

#[test]
fn adoption_requires_canonical_identity_and_an_exact_sorted_boot_set() {
    let binding = |id: &str, path: &str| MountRunBinding {
        mount_id: id.into(),
        guest_path: path.into(),
        generation: 1,
        startup: Default::default(),
    };
    let mut query = request(Command::AdoptRun {
        run_token: "12345678-1234-1234-1234-123456789abc".into(),
        bindings: vec![binding("one", "/workspace"), binding("two", "/other")],
    });
    query.ensure_valid().unwrap();
    query.generation += 1;
    assert!(query.ensure_valid().is_err());
    query.generation -= 1;
    let Command::AdoptRun {
        run_token: _,
        bindings,
    } = &mut query.command
    else {
        unreachable!()
    };
    bindings.reverse();
    assert!(query.ensure_valid().is_err());
    let Command::AdoptRun {
        run_token,
        bindings,
    } = &mut query.command
    else {
        unreachable!()
    };
    bindings.reverse();
    *run_token = "00000000-0000-0000-0000-000000000000".into();
    assert!(query.ensure_valid().is_err());
}

#[test]
fn capability_flags_require_the_complete_current_mount_contract() {
    let mut capabilities = MountCapabilities::current();
    capabilities.ensure_valid().unwrap();
    for version in 1..=3 {
        capabilities.mount_protocol_version = version;
        assert!(capabilities.ensure_valid().is_err());
    }
    capabilities = MountCapabilities::current();
    capabilities.startup_progress = false;
    assert!(capabilities.ensure_valid().is_err());
}

#[test]
fn protocol_compatible_helpers_do_not_imply_read_only_views() {
    let old: MountCapabilities =
        serde_json::from_str(r#"{"version":2,"mount_protocol_version":4,"startup_progress":true}"#)
            .unwrap();
    old.ensure_valid().unwrap();
    assert!(!old.read_only_views);
    assert!(MountCapabilities::current().read_only_views);
}

#[test]
fn oversized_progress_is_rejected_only_by_the_new_mount_run_contract() {
    let bindings: Vec<_> = (0..32)
        .map(|index| Binding {
            generation: 1,
            config: firemage_mount_types::GuestAttachmentConfig {
                include: firemage_mount_types::default_include_patterns(),
                attachment: firemage_mount_types::AttachmentDefinition {
                    mount_id: format!("00000000-0000-4000-8000-{index:012x}"),
                    guest_path: format!("/workspace-{index}/{}", "x".repeat(2048)),
                    startup: Default::default(),
                    direction: Default::default(),
                    read_only: false,
                    permissions: Default::default(),
                },
                limits: Default::default(),
                ignore: vec![],
            },
        })
        .collect();
    Config {
        generation: 1,
        mounts: bindings.clone(),
        terminal: None,
    }
    .ensure_valid()
    .unwrap();
    assert!(
        ensure_mount_run_bindings(
            &bindings
                .iter()
                .map(MountRunBinding::from)
                .collect::<Vec<_>>()
        )
        .is_err()
    );
}
