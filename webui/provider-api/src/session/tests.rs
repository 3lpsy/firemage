use super::*;

#[test]
fn previous_session_response_cannot_expire_new_login() {
    let old_request = generation();
    advance_session();
    assert!(!is_current(old_request));
    let current_request = generation();
    assert!(is_current(current_request));
}
