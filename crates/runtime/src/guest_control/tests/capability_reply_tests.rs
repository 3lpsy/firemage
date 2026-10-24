use firemage_guest_control_protocol::{
    Command, MOUNT_CONTROL_VERSION, MountCapabilities, Request, Response, Status, VERSION,
    read_frame, write_frame,
};
use firemage_mount_types::{MountRunPhase, VmMountStatus};

fn roundtrip(response: &Response) -> Response {
    let mut frame = vec![];
    write_frame(&mut frame, response).unwrap();
    read_frame(&mut frame.as_slice()).unwrap()
}

#[test]
fn capability_wire_reply_requires_progress_before_mount_run_adoption() {
    let request = Request {
        version: MOUNT_CONTROL_VERSION,
        request_id: "mount-capabilities".into(),
        expected_generation: 0,
        generation: 0,
        command: Command::MountCapabilities,
    };
    request.ensure_valid().unwrap();
    let mut response = Response {
        version: request.version,
        request_id: request.request_id.clone(),
        status: Status::default(),
        error: None,
        usb: None,
        shutdown: None,
        mount_capabilities: Some(MountCapabilities::current()),
        mount_progress: Some(VmMountStatus {
            phase: MountRunPhase::Preparing,
            ..Default::default()
        }),
    };
    super::super::response::ensure_valid(&request, &roundtrip(&response)).unwrap();
    // A current capability declaration alone cannot satisfy the v2 reply contract.
    response.mount_progress = None;
    assert!(super::super::response::ensure_valid(&request, &roundtrip(&response)).is_err());
    response.mount_progress = Some(VmMountStatus::default());
    response
        .mount_capabilities
        .as_mut()
        .unwrap()
        .mount_protocol_version = 1;
    assert!(super::super::response::ensure_valid(&request, &roundtrip(&response)).is_err());

    let legacy = Request {
        version: VERSION,
        command: Command::Status,
        ..request
    };
    response.version = VERSION;
    response.mount_capabilities = None;
    response.mount_progress = None;
    super::super::response::ensure_valid(&legacy, &roundtrip(&response)).unwrap();
}

#[test]
fn shutdown_capability_is_required_only_for_its_probe_and_never_advances_generation() {
    let mut request = Request {
        version: VERSION,
        request_id: "shutdown-capabilities".into(),
        expected_generation: 0,
        generation: 0,
        command: Command::ShutdownCapabilities,
    };
    let mut response = Response {
        version: VERSION,
        request_id: request.request_id.clone(),
        status: Status {
            generation: 42,
            ..Default::default()
        },
        error: None,
        usb: None,
        mount_capabilities: None,
        mount_progress: None,
        shutdown: None,
    };
    assert!(super::super::response::ensure_valid(&request, &response).is_err());
    response.shutdown = Some(firemage_guest_control_protocol::ShutdownCapabilities {
        managed_supervisor: true,
    });
    super::super::response::ensure_valid(&request, &roundtrip(&response)).unwrap();
    request.command = Command::Status;
    assert!(super::super::response::ensure_valid(&request, &response).is_err());
    request.command = Command::Shutdown;
    assert!(super::super::response::ensure_valid(&request, &response).is_err());
    response.shutdown = None;
    super::super::response::ensure_valid(&request, &response).unwrap();
}
