mod common;

use common::*;
use firemage_usbip_protocol::{
    Action, HEADER_BYTES, MAX_IN_FLIGHT_BYTES, MAX_PENDING, MAX_RECENT_COMPLETIONS,
    MAX_TRANSFER_BYTES, MAX_UNLINKS,
};

#[test]
fn full_interrupt_queue_still_accepts_unlink_and_recovers_capacity() {
    let mut state = session();
    for sequence in 0..MAX_PENDING as u32 {
        assert_eq!(
            state.accept_guest(&submit(sequence, 1, 2, 8, 0)).unwrap(),
            Action::Forward
        );
    }
    assert!(
        state
            .inspect_guest_header(&submit(200, 1, 2, 8, 0))
            .is_err()
    );
    assert_eq!(state.usage().pending_submits, MAX_PENDING);
    assert_eq!(
        state.inspect_guest_header(&unlink(201, 0)).unwrap(),
        HEADER_BYTES
    );
    state.accept_guest(&unlink(201, 0)).unwrap();
    state.accept_host(&unlinked(201, -104)).unwrap();
    assert_eq!(state.usage().pending_submits, MAX_PENDING - 1);
    state.accept_guest(&submit(202, 1, 2, 8, 0)).unwrap();
}

#[test]
fn zero_length_requests_and_large_in_reads_are_both_bounded() {
    let mut state = session();
    for sequence in 0..MAX_PENDING as u32 {
        state.accept_guest(&submit(sequence, 1, 1, 0, 0)).unwrap();
    }
    assert!(state.accept_guest(&submit(500, 1, 1, 0, 0)).is_err());
    assert_eq!(state.usage().in_flight_bytes, 0);
    let mut state = session();
    for sequence in 0..(MAX_IN_FLIGHT_BYTES / MAX_TRANSFER_BYTES) as u32 {
        state
            .accept_guest(&submit(sequence, 1, 1, MAX_TRANSFER_BYTES, 0))
            .unwrap();
    }
    assert!(state.accept_guest(&submit(500, 1, 1, 1, 0)).is_err());
    assert_eq!(state.usage().in_flight_bytes, MAX_IN_FLIGHT_BYTES);
    state.accept_host(&completion(0, 1, 0, 0)).unwrap();
    state.accept_guest(&submit(500, 1, 1, 1, 0)).unwrap();
}

#[test]
fn unknown_completed_and_repeated_unlinks_do_not_allocate_host_work() {
    let mut state = session();
    let Action::ReplyToGuest(response) = state.accept_guest(&unlink(1, 999)).unwrap() else {
        panic!()
    };
    assert_eq!(
        (word(&response, 0), word(&response, 4), word(&response, 20)),
        (4, 1, 0)
    );
    state.accept_guest(&submit(2, 1, 2, 8, 0)).unwrap();
    state.accept_guest(&unlink(3, 2)).unwrap();
    assert!(matches!(
        state.accept_guest(&unlink(4, 2)).unwrap(),
        Action::ReplyToGuest(_)
    ));
    assert_eq!(state.usage().pending_unlinks, 1);
    assert!(state.accept_guest(&unlink(3, 999)).is_err());
    assert!(state.accept_guest(&submit(3, 1, 1, 8, 0)).is_err());
    state.accept_host(&completion(2, 1, 4, 0)).unwrap();
    assert!(matches!(
        state.accept_guest(&unlink(5, 2)).unwrap(),
        Action::ReplyToGuest(_)
    ));
    assert!(state.accept_guest(&submit(2, 1, 1, 8, 0)).is_err());
    state.accept_host(&unlinked(3, 0)).unwrap();
    state.accept_guest(&submit(2, 1, 1, 8, 0)).unwrap();
}

#[test]
fn forwarded_unlink_count_has_an_independent_bound() {
    let mut state = session();
    for sequence in 0..=MAX_UNLINKS as u32 {
        state.accept_guest(&submit(sequence, 1, 2, 8, 0)).unwrap();
    }
    for sequence in 0..MAX_UNLINKS as u32 {
        state
            .accept_guest(&unlink(100 + sequence, sequence))
            .unwrap();
    }
    assert!(
        state
            .accept_guest(&unlink(200, MAX_UNLINKS as u32))
            .is_err()
    );
    assert!(matches!(
        state.accept_guest(&unlink(201, 999)).unwrap(),
        Action::ReplyToGuest(_)
    ));
    assert_eq!(state.usage().pending_unlinks, MAX_UNLINKS);
}

#[test]
fn unlink_before_queued_completion_retires_only_once_and_discards_late_data() {
    let mut state = session();
    state.accept_guest(&submit(1, 1, 1, 64, 0)).unwrap();
    state.accept_guest(&unlink(2, 1)).unwrap();
    state.accept_host(&unlinked(2, 0)).unwrap();
    assert_eq!(state.usage().pending_submits, 0);
    assert_eq!(state.usage().in_flight_bytes, 0);
    let response = completion(1, 1, 17, 0);
    assert_eq!(
        state
            .inspect_host_header(&response[..HEADER_BYTES])
            .unwrap(),
        HEADER_BYTES + 17
    );
    assert_eq!(
        state.accept_host(&response).unwrap(),
        Action::DiscardLateCompletion
    );
    assert_eq!(state.usage().recent_completions, 0);
    assert!(state.accept_host(&response).is_err());
    assert!(state.accept_host(&unlinked(2, 0)).is_err());
}

#[test]
fn sequence_wrap_is_legal_and_recent_completion_state_is_bounded() {
    let mut state = session();
    for sequence in [u32::MAX - 1, u32::MAX, 0, 1] {
        state.accept_guest(&submit(sequence, 1, 1, 1, 0)).unwrap();
        state.accept_host(&completion(sequence, 1, 1, 0)).unwrap();
    }
    for index in 0..MAX_RECENT_COMPLETIONS as u32 {
        state.accept_guest(&submit(index * 2, 1, 1, 1, 0)).unwrap();
        state
            .accept_guest(&unlink(index * 2 + 1, index * 2))
            .unwrap();
        state.accept_host(&unlinked(index * 2 + 1, 0)).unwrap();
    }
    assert_eq!(state.usage().recent_completions, MAX_RECENT_COMPLETIONS);
    state.accept_guest(&submit(1000, 1, 1, 8, 0)).unwrap();
    state.accept_guest(&unlink(1001, 1000)).unwrap();
    let before = state.usage();
    assert!(state.accept_host(&unlinked(1001, 0)).is_err());
    assert_eq!(state.usage(), before);
    // Saturation must never evict an old sequence and let its late reply retire a replacement request.
    assert!(state.accept_guest(&submit(0, 1, 1, 64, 0)).is_err());
    assert_eq!(
        state.accept_host(&completion(0, 1, 1, 0)).unwrap(),
        Action::DiscardLateCompletion
    );
    assert_eq!(state.usage().pending_submits, 1);
    assert_eq!(state.usage().in_flight_bytes, 8);
}
