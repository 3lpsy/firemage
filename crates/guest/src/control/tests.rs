use super::{path::directory_at, state::Control, terminal::Terminal};
use firemage_guest_control_protocol::{Command, Request, VERSION};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::{collections::VecDeque, fs::File, os::unix::fs::MetadataExt};

#[path = "tests/mount_rollback_tests.rs"]
mod mount_rollback_tests;
#[path = "tests/progress_tests.rs"]
mod progress_tests;

#[test]
fn private_state_refuses_symlinks_and_writable_existing_directories() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path(), root.path().join("state")).unwrap();
    assert!(directory_at(File::open(root.path()).unwrap(), "state", true).is_err());
    std::fs::remove_file(root.path().join("state")).unwrap();
    std::fs::create_dir(root.path().join("state")).unwrap();
    std::fs::set_permissions(
        root.path().join("state"),
        std::fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    assert!(directory_at(File::open(root.path()).unwrap(), "state", true).is_err());
    assert_eq!(
        std::fs::metadata(root.path().join("state")).unwrap().mode() & 0o777,
        0o777
    );
    std::fs::remove_dir(root.path().join("state")).unwrap();
    let result = directory_at(File::open(root.path()).unwrap(), "state", true);
    if unsafe { libc::geteuid() } == 0 {
        assert_eq!(result.unwrap().metadata().unwrap().mode() & 0o777, 0o700);
    } else {
        assert!(result.is_err());
    }
}

#[test]
fn retries_are_idempotent_but_stale_generations_and_reused_ids_fail() {
    let mut state = Control {
        generation: 0,
        completed: VecDeque::new(),
        mounts: crate::mounts::Registry::new(),
        terminal: Terminal::unavailable(),
        freezer: false,
        mount_listener: false,
        missing: vec![],
        usb: crate::usb::Registry::unavailable(),
    };
    let request = Request {
        version: VERSION,
        request_id: "first".into(),
        expected_generation: 0,
        generation: 1,
        command: Command::Terminal { config: None },
    };
    let apply = |state: &mut Control, request: &Request| {
        state.apply(
            request.clone(),
            firemage_guest_control_protocol::encode(request).unwrap(),
        )
    };
    assert!(apply(&mut state, &request).error.is_none());
    assert_eq!(state.generation, 1);
    assert!(apply(&mut state, &request).error.is_none());
    assert_eq!(state.generation, 1);
    let mut stale = request.clone();
    stale.request_id = "stale".into();
    assert!(apply(&mut state, &stale).error.is_some());
    let mut conflicting = request;
    conflicting.command = Command::Ready;
    assert!(
        apply(&mut state, &conflicting)
            .error
            .unwrap()
            .contains("reused")
    );
    let cached = state.completed.len();
    let mut query = Request {
        version: VERSION,
        request_id: "usb-capability".into(),
        expected_generation: 1,
        generation: 1,
        command: Command::UsbCapabilities,
    };
    let response = apply(&mut state, &query);
    assert!(response.error.is_none());
    response.usb.unwrap().ensure_valid().unwrap();
    assert_eq!(response.status.generation, 1);
    assert_eq!(state.completed.len(), cached);
    query.command = Command::Status;
    assert!(apply(&mut state, &query).usb.is_none());

    // Environment pushes apply at any generation, keep it and stay out of the replay cache.
    let push = Request {
        version: VERSION,
        request_id: "environment".into(),
        expected_generation: 0,
        generation: 0,
        command: Command::HardwareEnvironment {
            values: [("USBMUXD_SOCKET_ADDRESS".into(), Some("tcp://g:1".into()))].into(),
        },
    };
    let response = apply(&mut state, &push);
    assert!(response.error.is_none());
    assert_eq!(response.status.generation, 1);
    assert_eq!(state.generation, 1);
    assert_eq!(state.completed.len(), cached);
    let mut command = std::process::Command::new("true");
    state.terminal.overlay.apply(&mut command);
    assert_eq!(command.get_envs().count(), 1);
}
