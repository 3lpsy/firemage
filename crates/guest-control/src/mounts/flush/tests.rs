use super::Flush;

#[test]
fn only_a_matching_captured_request_can_commit_flush_and_reading_dirty_never_acknowledges() {
    let flush = Flush::default();
    flush.request("run-one", "token-one");
    assert_eq!(flush.capture("run-one").as_deref(), Some("token-one"));
    assert_eq!(flush.capture("run-two"), None);
    assert!(flush.is_forcing_sync());
    assert!(flush.is_forcing_sync());
    flush.committed("run-one", None);
    flush.committed("run-two", Some("token-one"));
    flush.committed("run-one", Some("token-old"));
    assert!(!flush.is_done("run-one", "token-one"));
    flush.committed("run-one", Some("token-one"));
    assert!(flush.is_done("run-one", "token-one"));
    assert!(!flush.is_forcing_sync());
    flush.request("run-one", "token-two");
    flush.committed("run-one", Some("token-one"));
    assert!(flush.is_forcing_sync());
    assert!(!flush.is_done("run-one", "token-two"));
    flush.adopt("run-two");
    assert!(!flush.is_forcing_sync());
    assert_eq!(flush.capture("run-two"), None);
}
