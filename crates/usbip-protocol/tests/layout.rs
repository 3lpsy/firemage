mod common;

use common::*;
use firemage_usbip_protocol::DescriptorLayout;

#[test]
fn descriptor_layout_selects_alternates_and_bidirectional_control_endpoints() {
    let layout = DescriptorLayout::parse(&descriptors()).unwrap();
    assert_eq!(layout.interfaces().count(), 6);
    assert!(!layout.is_hub());
    let mut state = from_layout(layout, 1, &[(0, 1)]);
    assert!(state.accept_guest(&submit(1, 1, 1, 8, 1)).is_err());
    let mut input = control(2, [0xc0, 20, 0, 0, 0, 0, 8, 0]);
    put(&mut input, 16, 4);
    state.accept_guest(&input).unwrap();
    let mut output = control(3, [0x40, 20, 0, 0, 0, 0, 8, 0]);
    put(&mut output, 16, 4);
    state.accept_guest(&output).unwrap();
}

#[test]
fn malformed_descriptor_structure_cannot_change_frame_interpretation() {
    let original = descriptors();
    for (offset, value) in [
        (0, 17),
        (17, 3),
        (18, 0),
        (20, 0xff),
        (22, 10),
        (27, 1),
        (31, 0),
        (38, 0),
    ] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        assert!(
            DescriptorLayout::parse(&bytes).is_err(),
            "accepted malformed descriptor at {offset}"
        );
    }
    for length in 0..original.len() {
        assert!(
            DescriptorLayout::parse(&original[..length]).is_err(),
            "accepted truncated descriptors at {length}"
        );
    }
    let no_default = device(&[configuration(1, 1, &[interface(0, 1, 0xff, &[(0x81, 2)])])]);
    assert!(DescriptorLayout::parse(&no_default).is_err());
    let overlap = device(&[configuration(
        1,
        2,
        &[
            interface(0, 0, 0xff, &[(0x81, 2)]),
            interface(1, 0, 0xff, &[(0x81, 3)]),
        ],
    )]);
    assert!(DescriptorLayout::parse(&overlap).is_err());
}

#[test]
fn class_and_stream_metadata_remain_available_for_host_preflight() {
    let mut uas = interface(0, 0, 8, &[(0x81, 2)]);
    uas[6] = 6;
    uas[7] = 0x62;
    uas.extend([6, 0x30, 0, 4, 0, 0]);
    let blob = device(&[configuration(1, 1, &[uas])]);
    let layout = DescriptorLayout::parse(&blob).unwrap();
    let interface = layout.interfaces().next().unwrap();
    assert_eq!(
        (interface.class, interface.subclass, interface.protocol),
        (8, 6, 0x62)
    );
    assert!(layout.is_bulk_streams_present());
    let mut hub = descriptors();
    hub[4] = 9;
    assert!(DescriptorLayout::parse(&hub).unwrap().is_hub());
}

#[test]
fn set_interface_blocks_its_interface_until_a_successful_completion() {
    let mut state = session();
    state.accept_guest(&submit(1, 1, 2, 8, 0)).unwrap();
    let change = control(2, [1, 11, 1, 0, 0, 0, 0, 0]);
    state.accept_guest(&change).unwrap();
    assert!(state.accept_guest(&submit(3, 1, 1, 8, 0)).is_err());
    state.accept_guest(&submit(4, 1, 2, 8, 0)).unwrap();
    assert_eq!(state.alternate(0), Some(0));
    finish_change(&mut state, 2);
    assert_eq!(state.alternate(0), Some(1));
    let mut iso = submit(5, 1, 1, 8, 1);
    iso.extend(packet(0, 8, 0, -18));
    state.accept_guest(&iso).unwrap();
    assert!(
        state
            .accept_guest(&control(6, [1, 11, 0, 0, 0, 0, 0, 0]))
            .is_err()
    );
}

#[test]
fn configuration_change_has_a_device_wide_barrier_and_resets_alternates() {
    let mut state = session();
    state.accept_guest(&submit(1, 1, 2, 8, 0)).unwrap();
    let change = control(2, [0, 9, 2, 0, 0, 0, 0, 0]);
    assert!(state.accept_guest(&change).is_err());
    state.accept_host(&completion(1, 1, 0, 0)).unwrap();
    state.accept_guest(&change).unwrap();
    assert!(state.accept_guest(&submit(3, 1, 2, 8, 0)).is_err());
    finish_change(&mut state, 2);
    assert_eq!(state.configuration(), 2);
    assert_eq!(state.alternate(1), None);
    assert!(state.accept_guest(&submit(4, 1, 2, 8, 0)).is_err());
    state
        .accept_guest(&control(5, [0, 9, 0, 0, 0, 0, 0, 0]))
        .unwrap();
    finish_change(&mut state, 5);
    assert_eq!(state.configuration(), 0);
    assert!(state.accept_guest(&submit(6, 1, 1, 8, 0)).is_err());
    state
        .accept_guest(&control(7, [0x80, 6, 0, 1, 0, 0, 18, 0]))
        .unwrap();
}

#[test]
fn failed_or_cancelled_layout_changes_require_reconnect_without_guessing() {
    for setup in [
        [0, 9, 2, 0, 0, 0, 0, 0],
        [1, 11, 1, 0, 0, 0, 0, 0],
        [0x23, 3, 4, 0, 1, 0, 0, 0],
    ] {
        let mut state = session();
        state.accept_guest(&control(1, setup)).unwrap();
        let before = state.usage();
        let mut failed = completion(1, 0, 0, 0);
        put(&mut failed, 20, (-19_i32) as u32);
        assert!(
            state
                .accept_host(&failed)
                .unwrap_err()
                .to_string()
                .contains("reconnect")
        );
        assert_eq!(state.usage(), before);
        state.accept_guest(&unlink(2, 1)).unwrap();
        let before = state.usage();
        assert!(
            state
                .accept_host(&unlinked(2, 0))
                .unwrap_err()
                .to_string()
                .contains("reconnect")
        );
        assert_eq!(state.usage(), before);
        assert_eq!(state.configuration(), 1);
        assert_eq!(state.alternate(0), Some(0));
    }
}

#[test]
fn successful_kernel_reset_preserves_the_tracked_configuration_and_alternates() {
    let mut state = session_with(1, &[(0, 1)]);
    state
        .accept_guest(&control(1, [0x23, 3, 4, 0, 1, 0, 0, 0]))
        .unwrap();
    assert!(state.accept_guest(&submit(2, 1, 2, 8, 0)).is_err());
    finish_change(&mut state, 1);
    assert_eq!((state.configuration(), state.alternate(0)), (1, Some(1)));
    state.accept_guest(&submit(3, 1, 2, 8, 0)).unwrap();
}

#[test]
fn full_frame_acceptance_rechecks_layout_after_header_inspection() {
    let mut state = session_with(1, &[(0, 1)]);
    let mut frame = submit(1, 1, 1, 8, 1);
    frame.extend(packet(0, 8, 0, -18));
    state
        .inspect_guest_header(&frame[..firemage_usbip_protocol::HEADER_BYTES])
        .unwrap();
    state
        .accept_guest(&control(2, [1, 11, 0, 0, 0, 0, 0, 0]))
        .unwrap();
    finish_change(&mut state, 2);
    assert!(state.accept_guest(&frame).is_err());
    assert_eq!(state.usage().pending_submits, 0);
}
