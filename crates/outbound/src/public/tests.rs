use super::PublicResolver;

#[test]
fn public_host_addresses_require_exact_grants() {
    let public = "93.184.215.14".parse().unwrap();
    let private = "10.10.0.10".parse().unwrap();
    let resolver = PublicResolver::new(&["*.example.internal".into()]);

    // The last argument supplies the interface observation without changing host networking.
    for host in [
        "download.example.internal",
        "unlisted.example",
        "93.184.215.14",
    ] {
        assert!(resolver.is_allowed_address(host, public, false), "{host}");
        assert!(!resolver.is_allowed_address(host, public, true), "{host}");
    }
    assert!(resolver.is_allowed_address("download.example.internal", private, false));
    assert!(!resolver.is_allowed_address("download.example.internal", private, true));
    assert!(!resolver.is_allowed_address("unlisted.example", private, false));

    let named = PublicResolver::new(&["download.example.internal".into()]);
    assert!(named.is_allowed_address("DOWNLOAD.example.internal.", public, true));
    assert!(!named.is_allowed_address("other.example.internal", public, true));
    assert!(!named.is_allowed_address("93.184.215.14", public, true));

    let literal = PublicResolver::new(&["93.184.215.14".into()]);
    assert!(literal.is_allowed_address("93.184.215.14", public, true));
    assert!(literal.is_allowed_address("[::ffff:93.184.215.14]", public, true));
    assert!(!literal.is_allowed_address("download.example.internal", public, true));
}
