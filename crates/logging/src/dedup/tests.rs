use super::*;

#[test]
fn errors_log_on_change_and_recovery_once() {
    let dedup = Dedup::default();
    assert!(dedup.is_new(&"vm-1", "connect refused"));
    assert!(!dedup.is_new(&"vm-1", "connect refused"));
    assert!(dedup.is_new(&"vm-2", "connect refused"));
    assert!(dedup.is_new(&"vm-1", "timed out"));
    assert!(dedup.is_cleared(&"vm-1"));
    assert!(!dedup.is_cleared(&"vm-1"));
    assert!(dedup.is_new(&"vm-1", "timed out"));
}
