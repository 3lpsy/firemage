#![allow(unsafe_code)]
use super::{state::Control, terminal::Terminal};
use firemage_guest_control_protocol::{Command, Request, VERSION};
use std::collections::VecDeque;

mod mount_rollback;
mod progress;

#[test]
fn retries_are_idempotent_but_stale_generations_and_reused_ids_fail() {
    let mut state = Control {
        generation: 0,
        completed: VecDeque::new(),
        mounts: crate::mounts::Registry::new().unwrap(),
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
