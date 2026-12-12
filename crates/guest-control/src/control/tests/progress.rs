use crate::mount_progress::ProgressView;
use firemage_guest_control_protocol::{
    Command, MOUNT_CONTROL_VERSION, Request, Response, read_frame, write_frame,
};
use firemage_mount_types::{MountRunPhase, MountStatusAvailability, VmMountStatus};

#[test]
fn fast_capabilities_and_status_frames_include_the_current_progress_view() {
    let view = ProgressView::new().unwrap();
    for status in [
        VmMountStatus::default(),
        VmMountStatus {
            phase: MountRunPhase::Preparing,
            ..Default::default()
        },
        VmMountStatus {
            availability: MountStatusAvailability::Current,
            phase: MountRunPhase::Active,
            run_token: Some("12345678-1234-1234-1234-123456789abc".into()),
            mounts: vec![],
        },
    ] {
        view.publish(status.clone()).unwrap();
        for command in [Command::MountCapabilities, Command::MountStatus] {
            let request = Request {
                version: MOUNT_CONTROL_VERSION,
                request_id: "fast-progress".into(),
                expected_generation: 7,
                generation: 7,
                command,
            };
            let mut request_frame = vec![];
            write_frame(&mut request_frame, &request).unwrap();
            let decoded: Request = read_frame(&mut request_frame.as_slice()).unwrap();
            decoded.ensure_valid().unwrap();
            let response = super::super::progress::reply(&decoded, &view).unwrap();
            let mut response_frame = vec![];
            write_frame(&mut response_frame, &response).unwrap();
            let decoded: Response = read_frame(&mut response_frame.as_slice()).unwrap();
            assert_eq!(decoded.version, request.version);
            assert_eq!(decoded.request_id, request.request_id);
            assert!(decoded.error.is_none() && decoded.usb.is_none());
            let progress = decoded.mount_progress.unwrap();
            progress.ensure_valid().unwrap();
            assert_eq!(progress, status);
            if matches!(request.command, Command::MountCapabilities) {
                decoded.mount_capabilities.unwrap().ensure_valid().unwrap();
            } else {
                assert!(decoded.mount_capabilities.is_none());
            }
        }
    }
}
