use super::*;
use firemage_mount_sync::{WorkInterruption, work_interruption};

#[test]
fn peer_stop_and_incomplete_counts_cannot_report_success() {
    let stop = AtomicBool::new(true);
    let stopped = run(
        0..2,
        Work {
            checkpoint: &|| panic!("stopped lane must not checkpoint"),
            flush: &|_| panic!("stopped lane must not flush"),
        },
        &stop,
    );
    assert_eq!(stopped.completed, 0);
    assert!(matches!(stopped.state, State::PeerStopped));
    assert!(finish([stopped], 2).is_err());
    assert!(
        finish(
            [Outcome {
                completed: 1,
                state: State::Complete
            }],
            2
        )
        .is_err()
    );
    assert!(
        finish(
            [Outcome {
                completed: 3,
                state: State::Complete
            }],
            2
        )
        .is_err()
    );
}

#[test]
fn captured_error_selection_ignores_report_order_and_peer_stop() {
    for reverse in [false, true] {
        let stop = AtomicBool::new(false);
        let mut outcomes = [
            Outcome::failed(2, 0, io::Error::from_raw_os_error(libc::EIO), &stop),
            Outcome::failed(0, 0, work_interruption(WorkInterruption::Canceled), &stop),
            Outcome::failed(1, 0, io::Error::from_raw_os_error(libc::ENOSPC), &stop),
            Outcome {
                completed: 0,
                state: State::PeerStopped,
            },
        ];
        if reverse {
            outcomes.reverse();
        }
        assert_eq!(
            finish(outcomes, 4).unwrap_err().raw_os_error(),
            Some(libc::ENOSPC)
        );
    }
}
