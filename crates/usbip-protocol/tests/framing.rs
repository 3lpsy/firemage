mod common;

use common::*;
use firemage_usbip_protocol::{
    Action, DescriptorLayout, DeviceSession, HEADER_BYTES, MAX_TRANSFER_BYTES,
};

#[test]
fn malformed_headers_reject_before_payload_allocation_and_leave_accounting_unchanged() {
    let state = session();
    let original = submit(1, 1, 1, 8, 0);
    for (offset, value) in [
        (0, 99),
        (8, DEVICE + 1),
        (12, 2),
        (16, 16),
        (24, u32::MAX),
        (24, MAX_TRANSFER_BYTES as u32 + 1),
        (32, u32::MAX),
        (20, 4),
        (20, 0x8000_0000),
        (36, u32::MAX),
    ] {
        let mut header = original.clone();
        put(&mut header, offset, value);
        assert!(
            state.inspect_guest_header(&header).is_err(),
            "accepted malformed field at {offset}"
        );
    }
    assert_eq!(state.usage().pending_submits, 0);
    let mut empty_scatter = submit(2, 1, 1, 0, 0);
    put(&mut empty_scatter, 20, 0x40000);
    assert!(state.inspect_guest_header(&empty_scatter).is_err());
    for length in 0..HEADER_BYTES {
        assert!(state.inspect_guest_header(&original[..length]).is_err());
    }
    let mut state = session();
    let valid = submit(1, 0, 1, 8, 0);
    assert_eq!(
        state.inspect_guest_header(&valid[..HEADER_BYTES]).unwrap(),
        HEADER_BYTES + 8
    );
    assert_eq!(state.usage().pending_submits, 0);
    assert!(state.accept_guest(&valid[..HEADER_BYTES]).is_err());
    let mut too_long = valid.clone();
    too_long.push(0);
    assert!(state.accept_guest(&too_long).is_err());
    state.accept_guest(&valid).unwrap();
    assert!(state.accept_guest(&valid).is_err());
    assert_eq!(state.usage().pending_submits, 1);
}

#[test]
fn control_lengths_directions_and_layout_mutations_have_explicit_validation() {
    let mut state = session();
    for setup in [
        [0, 5, 3, 0, 0, 0, 0, 0],
        [0, 9, 99, 0, 0, 0, 0, 0],
        [1, 11, 1, 0, 99, 0, 0, 0],
        [0, 9, 1, 0, 1, 0, 0, 0],
    ] {
        assert!(state.accept_guest(&control(1, setup)).is_err());
    }
    let mut mismatched = control(1, [0xc0, 99, 0, 0, 0, 0, 8, 0]);
    put(&mut mismatched, 24, 7);
    assert!(state.inspect_guest_header(&mismatched).is_err());
    put(&mut mismatched, 24, 8);
    put(&mut mismatched, 12, 0);
    assert!(state.inspect_guest_header(&mismatched).is_err());
    for (sequence, setup) in [
        (1, [0xc0, 99, 0, 0, 0, 0, 8, 0]),
        (2, [0x21, 9, 1, 0, 0, 0, 8, 0]),
    ] {
        state.accept_guest(&control(sequence, setup)).unwrap();
    }
}

#[test]
fn storage_reused_control_setup_does_not_change_bulk_framing_or_layout() {
    let mut state = session();
    let max_lun = [0xa1, 0xfe, 0, 0, 0, 0, 1, 0];
    state.accept_guest(&control(1, max_lun)).unwrap();
    state.accept_host(&completion(1, 1, 1, 0)).unwrap();

    // usb-storage reuses its control URB for the 31-byte command wrapper and status reply.
    for (sequence, direction, length) in [(2, 0, 31), (3, 1, 13)] {
        let mut request = submit(sequence, direction, 1, length, 0);
        request[40..48].copy_from_slice(&max_lun);
        assert_eq!(
            state
                .inspect_guest_header(&request[..HEADER_BYTES])
                .unwrap(),
            HEADER_BYTES + if direction == 0 { length } else { 0 }
        );
        assert_eq!(state.accept_guest(&request).unwrap(), Action::Forward);
        assert_eq!(
            state
                .accept_host(&completion(sequence, direction, length, 0))
                .unwrap(),
            Action::Forward
        );
    }
    assert_eq!(state.usage().pending_submits, 0);

    // Apparent mutations in a non-control header cannot create a layout barrier or gain authority.
    let mut request = submit(4, 1, 1, 8, 0);
    request[40..48].copy_from_slice(&[0, 9, 2, 0, 0, 0, 0, 0]);
    assert_eq!(state.accept_guest(&request).unwrap(), Action::Forward);
    assert_eq!(
        state.accept_guest(&submit(5, 1, 2, 8, 0)).unwrap(),
        Action::Forward
    );
    assert_eq!(
        state.accept_host(&completion(4, 1, 8, 0)).unwrap(),
        Action::Forward
    );
    assert!(state.accept_guest(&submit(6, 1, 15, 8, 0)).is_err());
    assert!(
        state
            .accept_guest(&control(6, [0, 9, 2, 0, 0, 0, 1, 0]))
            .is_err()
    );
}

#[test]
fn response_framing_uses_request_direction_and_rejects_unknown_or_malformed_results() {
    let mut state = session();
    assert!(state.inspect_host_header(&completion(99, 0, 0, 0)).is_err());
    state.accept_guest(&submit(1, 1, 1, 8, 0)).unwrap();
    let before = state.usage();
    for (offset, value) in [
        (0, 1),
        (4, 2),
        (8, DEVICE),
        (12, 1),
        (16, 1),
        (20, 1),
        (24, 9),
        (32, 1),
        (36, 1),
    ] {
        let mut response = completion(1, 0, 0, 0);
        put(&mut response, offset, value);
        assert!(
            state.inspect_host_header(&response).is_err(),
            "accepted malformed response at {offset}"
        );
    }
    let response = completion(1, 1, 8, 0);
    assert_eq!(
        state
            .inspect_host_header(&response[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 8
    );
    assert!(state.accept_host(&response[..HEADER_BYTES]).is_err());
    assert_eq!(state.usage(), before);
    state.accept_host(&response).unwrap();
    assert!(state.accept_host(&response).is_err());
    state.accept_guest(&submit(2, 0, 1, 8, 0)).unwrap();
    let response = completion(2, 0, 8, 0);
    assert_eq!(state.inspect_host_header(&response).unwrap(), HEADER_BYTES);
    state.accept_host(&response).unwrap();
}

#[test]
fn scatterlist_backing_memory_cannot_be_freed_as_individual_urb_buffers() {
    let mut state = session();
    let mut request = submit(1, 1, 1, 16, 0);
    put(&mut request, 20, 0x40100);
    assert!(state.inspect_guest_header(&request).is_err());
    assert!(state.accept_guest(&request).is_err());
    assert_eq!(state.usage().pending_submits, 0);
    for (sequence, flags) in [(2, 0x40000), (3, 0x100)] {
        put(&mut request, 4, sequence);
        put(&mut request, 20, flags);
        state.accept_guest(&request).unwrap();
    }
}

fn deliver(state: &mut DeviceSession, wire: &[u8], host: bool) {
    let mut buffer = Vec::new();
    for chunk in wire.chunks(17) {
        buffer.extend_from_slice(chunk);
        while buffer.len() >= HEADER_BYTES {
            let length = if host {
                state.inspect_host_header(&buffer[..HEADER_BYTES])
            } else {
                state.inspect_guest_header(&buffer[..HEADER_BYTES])
            }
            .unwrap();
            if buffer.len() < length {
                break;
            }
            let frame: Vec<_> = buffer.drain(..length).collect();
            let action = if host {
                state.accept_host(&frame)
            } else {
                state.accept_guest(&frame)
            }
            .unwrap();
            assert_eq!(action, Action::Forward);
        }
    }
    assert!(buffer.is_empty());
}

#[test]
fn fragmented_and_coalesced_control_bulk_interrupt_and_iso_keep_frame_boundaries() {
    let descriptors = device(&[configuration(
        1,
        3,
        &[
            interface(0, 0, 0xff, &[(1, 2), (0x81, 2)]),
            interface(1, 0, 3, &[(0x82, 3)]),
            interface(2, 0, 14, &[(3, 1), (0x83, 1)]),
        ],
    )]);
    let mut state = from_layout(DescriptorLayout::parse(&descriptors).unwrap(), 1, &[]);
    let mut frames = vec![
        control(1, [0xc0, 77, 0, 0, 0, 0, 8, 0]),
        submit(2, 0, 1, 31, 0),
        submit(3, 1, 1, 16, 0),
        submit(4, 1, 2, 8, 0),
    ];
    for (sequence, direction) in [(5, 1), (6, 0)] {
        let mut frame = submit(sequence, direction, 3, 12, 2);
        frame.extend(packet(0, 4, 0, -18));
        frame.extend(packet(8, 4, 0, -18));
        frames.push(frame);
    }
    deliver(&mut state, &frames.concat(), false);
    assert_eq!(state.usage().pending_submits, 6);
    let mut responses = vec![
        completion(4, 1, 3, 0),
        completion(2, 0, 31, 0),
        completion(3, 1, 9, 0),
        completion(1, 1, 7, 0),
    ];
    for (sequence, direction) in [(5, 1), (6, 0)] {
        let mut frame = completion(sequence, direction, 7, 2);
        frame.extend(packet(0, 4, 3, 0));
        frame.extend(packet(8, 4, 4, 0));
        responses.push(frame);
    }
    deliver(&mut state, &responses.concat(), true);
    assert_eq!(state.usage().pending_submits, 0);
    assert_eq!(state.usage().in_flight_bytes, 0);
}
