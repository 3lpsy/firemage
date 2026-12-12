use super::*;

#[test]
fn membership_includes_nested_sessions_but_not_siblings_or_services() {
    for value in [
        "0::/firemage-workload",
        "0::/firemage-workload/sessions",
        "0::/firemage-workload/nested/job",
    ] {
        assert!(is_member(value));
    }
    for value in [
        "0::/",
        "0::/firemage-workload-other",
        "0::/services",
        "1::/firemage-workload",
    ] {
        assert!(!is_member(value));
    }
}
