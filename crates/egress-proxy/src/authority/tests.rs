#[test]
fn invalid_explicit_ports_never_use_defaults() {
    for authority in [
        "example.com:65536",
        "example.com:abc",
        "example.com:",
        "example.com:0",
        "user@example.com",
        "example.com.:443",
    ] {
        assert!(super::parse(authority, 80).is_err(), "{authority}");
    }
    assert_eq!(
        super::parse("example.com:443", 80).unwrap(),
        ("example.com".into(), 443)
    );
    assert_eq!(
        super::parse("[::1]:8080", 80).unwrap(),
        ("::1".into(), 8080)
    );
}
