use crate::authority_host;

#[test]
fn network_errors_are_readable_and_do_not_hide_http_or_session_failures() {
    let generation = crate::session::generation();
    let interrupted = crate::ApiError::interrupted(generation, None);
    assert!(interrupted.is_transport());
    assert_eq!(
        interrupted.to_string(),
        "Connection to Firemage was interrupted. Check the current state before retrying."
    );
    let rejected = crate::ApiError::interrupted(generation, Some(403));
    assert!(!rejected.is_transport());
    assert_eq!(rejected.status, 403);
    crate::session::advance_session();
    let stale = crate::ApiError::interrupted(generation, None);
    assert!(!stale.is_transport());
    assert_eq!(stale.to_string(), "Session changed; retry the request");
}

#[test]
fn authorities_bracket_ipv6_and_canonicalize_mapped_ipv4() {
    for (host, expected) in [
        ("fd30:0000:0000:0000:0000:0000:0000:0001", "[fd30::1]"),
        ("[fd30::1]", "[fd30::1]"),
        ("::ffff:192.0.2.10", "192.0.2.10"),
        ("192.0.2.10", "192.0.2.10"),
        ("upstream.example.test", "upstream.example.test"),
    ] {
        assert_eq!(authority_host(host), expected);
    }
}
