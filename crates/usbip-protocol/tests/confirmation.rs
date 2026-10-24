mod common;

use common::*;
use firemage_usbip_protocol::{Action, DescriptorLayout, DeviceSession, TransferType};

#[test]
fn session_start_requires_actual_host_endpoint_agreement() {
    let layout = DescriptorLayout::parse(&descriptors()).unwrap();
    let original = layout.expected_layout(1, &[]).unwrap();
    let mut wrong = original.clone();
    wrong.endpoints.pop();
    assert!(DeviceSession::new(DEVICE, layout.clone(), &wrong).is_err());
    let mut wrong = original.clone();
    wrong.endpoints[0].transfer_type = TransferType::Isochronous;
    assert!(DeviceSession::new(DEVICE, layout.clone(), &wrong).is_err());
    let mut reordered = original;
    reordered.alternates.reverse();
    reordered.endpoints.reverse();
    DeviceSession::new(DEVICE, layout, &reordered).unwrap();
}

#[test]
fn successful_mutation_response_remains_held_until_trusted_cached_layout_confirmation() {
    let mut state = session();
    state
        .accept_guest(&control(1, [1, 11, 1, 0, 0, 0, 0, 0]))
        .unwrap();
    let Action::ConfirmLayout { sequence, expected } =
        state.accept_host(&completion(1, 0, 0, 0)).unwrap()
    else {
        panic!();
    };
    assert_eq!(sequence, 1);
    assert_eq!(state.alternate(0), Some(0));
    assert_eq!(state.usage().pending_submits, 1);
    assert!(state.accept_guest(&submit(2, 1, 1, 8, 0)).is_err());
    state.accept_guest(&submit(3, 1, 2, 8, 0)).unwrap();
    let old_cached = DescriptorLayout::parse(&descriptors())
        .unwrap()
        .expected_layout(1, &[])
        .unwrap();
    assert!(state.confirm_layout(1, &old_cached).is_err());
    assert!(state.confirm_layout(9, &expected).is_err());
    let mut wrong_type = expected.clone();
    wrong_type.endpoints[0].transfer_type = TransferType::Bulk;
    assert!(state.confirm_layout(1, &wrong_type).is_err());
    let mut missing_endpoint = expected.clone();
    missing_endpoint.endpoints.pop();
    assert!(state.confirm_layout(1, &missing_endpoint).is_err());
    assert!(state.accept_host(&completion(1, 0, 0, 0)).is_err());
    assert_eq!(state.alternate(0), Some(0));
    assert_eq!(state.confirm_layout(1, &expected).unwrap(), Action::Forward);
    assert_eq!(state.alternate(0), Some(1));
    assert_eq!(state.usage().pending_submits, 1);
    assert!(state.confirm_layout(1, &expected).is_err());
}

#[test]
fn cancellation_during_host_confirmation_cannot_commit_a_layout() {
    let mut state = session();
    state
        .accept_guest(&control(1, [0, 9, 2, 0, 0, 0, 0, 0]))
        .unwrap();
    let Action::ConfirmLayout { expected, .. } =
        state.accept_host(&completion(1, 0, 0, 0)).unwrap()
    else {
        panic!();
    };
    state.accept_guest(&unlink(2, 1)).unwrap();
    assert!(state.confirm_layout(1, &expected).is_err());
    assert_eq!(state.configuration(), 1);
    assert!(state.accept_host(&unlinked(2, 0)).is_err());
}
