use super::{Misses, VmmTolerance};
use std::time::Duration;

#[test]
fn a_run_counts_consecutive_misses_per_vm_and_ends_when_cleared() {
    let misses = Misses::default();
    assert_eq!(misses.record("a").count, 1);
    assert_eq!(misses.record("a").count, 2);
    assert_eq!(misses.record("b").count, 1);
    misses.backdate("a", Duration::from_secs(60));
    assert!(misses.record("a").elapsed() >= Duration::from_secs(60));
    assert!(misses.clear("a"));
    assert!(!misses.clear("a"));
    let restarted = misses.record("a");
    assert_eq!(restarted.count, 1);
    assert!(restarted.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_proven_quarantine_note_is_consumed_once() {
    let tolerance = VmmTolerance::default();
    assert!(!tolerance.take_proven_quarantine("a"));
    tolerance.note_proven_quarantine("a");
    assert!(tolerance.take_proven_quarantine("a"));
    assert!(!tolerance.take_proven_quarantine("a"));
    tolerance.note_proven_quarantine("a");
    tolerance.probes.record("a");
    tolerance.forget("a");
    assert!(!tolerance.take_proven_quarantine("a"));
    assert_eq!(tolerance.probes.record("a").count, 1);
}
