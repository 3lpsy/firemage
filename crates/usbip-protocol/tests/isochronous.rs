mod common;

use common::*;
use firemage_usbip_protocol::{Action, DeviceSession, HEADER_BYTES, MAX_ISO_PACKETS};

fn iso_session() -> DeviceSession {
    session_with(2, &[])
}

#[test]
fn iso_in_replies_use_compact_data_and_original_packet_offsets() {
    let mut state = iso_session();
    let mut request = submit(1, 1, 1, 32, 2);
    request.extend(packet(0, 8, 0, -18));
    request.extend(packet(16, 8, 0, -18));
    assert_eq!(
        state
            .inspect_guest_header(&request[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 32
    );
    state.accept_guest(&request).unwrap();
    let mut response = completion(1, 1, 7, 2);
    response.extend(packet(0, 8, 3, 0));
    response.extend(packet(16, 8, 4, 0));
    assert_eq!(
        state
            .inspect_host_header(&response[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 7 + 32
    );
    assert_eq!(state.accept_host(&response).unwrap(), Action::Forward);
    assert_eq!(state.usage().in_flight_bytes, 0);
}

#[test]
fn iso_out_has_full_request_buffer_and_no_reply_payload() {
    let mut state = iso_session();
    let mut request = submit(1, 0, 1, 32, 2);
    request.extend(packet(4, 8, 0, -18));
    request.extend(packet(16, 8, 0, -18));
    assert_eq!(
        state
            .inspect_guest_header(&request[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 32 + 32
    );
    state.accept_guest(&request).unwrap();
    let mut response = completion(1, 0, 16, 2);
    response.extend(packet(4, 8, 8, 0));
    response.extend(packet(16, 8, 8, 0));
    assert_eq!(
        state
            .inspect_host_header(&response[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 32
    );
    state.accept_host(&response).unwrap();
}

#[test]
fn iso_counts_offsets_and_completion_sums_are_validated_before_state_changes() {
    let mut state = iso_session();
    for descriptor in [
        packet(u32::MAX, 8, 0, 0),
        packet(0, u32::MAX, 0, 0),
        packet(0, 8, 1, 0),
        packet(1, 8, 0, 0),
    ] {
        let mut request = submit(1, 1, 1, 16, 1);
        request.extend(descriptor);
        assert!(state.accept_guest(&request).is_err());
        assert_eq!(state.usage().pending_submits, 0);
    }
    let mut request = submit(1, 1, 1, 16, 2);
    request.extend(packet(0, 8, 0, 0));
    request.extend(packet(4, 8, 0, 0));
    assert!(state.accept_guest(&request).is_err());
    assert!(
        state
            .inspect_guest_header(&submit(1, 1, 1, 0, MAX_ISO_PACKETS + 1))
            .is_err()
    );
    let mut request = submit(1, 1, 1, 16, 1);
    request.extend(packet(0, 8, 0, -18));
    state.accept_guest(&request).unwrap();
    let before = state.usage();
    for descriptor in [
        packet(1, 8, 4, 0),
        packet(0, 9, 4, 0),
        packet(0, 8, 9, 0),
        packet(0, 8, 3, 0),
    ] {
        let mut response = completion(1, 1, 4, 1);
        response.extend(descriptor);
        assert!(state.accept_host(&response).is_err());
        assert_eq!(state.usage(), before);
    }
}

#[test]
fn endpoint_layout_prevents_guest_chosen_iso_framing_and_preserves_zero_packet_iso() {
    let state = session();
    assert!(state.inspect_guest_header(&submit(1, 1, 1, 8, 1)).is_err());
    assert!(state.inspect_guest_header(&submit(1, 1, 2, 8, 1)).is_err());
    let mut state = iso_session();
    state.accept_guest(&submit(1, 1, 1, 0, 0)).unwrap();
    state.accept_host(&completion(1, 1, 0, 0)).unwrap();
    let mut request = submit(2, 1, 1, 8, 1);
    put(&mut request, 20, 0x40000);
    assert!(state.inspect_guest_header(&request).is_err());
}

#[test]
fn late_iso_completion_after_unlink_is_consumed_with_its_original_layout() {
    let mut state = iso_session();
    let mut request = submit(1, 1, 1, 16, 1);
    request.extend(packet(0, 8, 0, -18));
    state.accept_guest(&request).unwrap();
    state.accept_guest(&unlink(2, 1)).unwrap();
    state.accept_host(&unlinked(2, 0)).unwrap();
    let mut response = completion(1, 1, 4, 1);
    response.extend(packet(0, 8, 4, 0));
    assert_eq!(
        state.accept_host(&response).unwrap(),
        Action::DiscardLateCompletion
    );
    assert_eq!(state.usage().pending_submits, 0);
}
