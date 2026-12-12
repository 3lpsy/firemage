use crate::object_source::Source;
use serde_json::json;
use std::sync::atomic::Ordering;

#[test]
fn source_only_accepts_isolated_loopback_and_shares_revocation() {
    let source: Source = serde_json::from_value(json!({"endpoint":"http://127.0.0.1:9876", "bucket":"bench", "access_key":"fixture-key", "secret_key":"fixture-secret"})).unwrap();
    source.ensure_valid().unwrap();
    let clone = source.clone();
    source.set_revoked(true);
    assert!(clone.revocation().load(Ordering::Acquire));
    for endpoint in [
        "http://localhost:9876",
        "http://192.0.2.1:9876",
        "https://127.0.0.1:9876",
        "http://127.0.0.1:0",
        "http://127.0.0.1:9876/path",
        "http://x@127.0.0.1:9876",
        "http://127.0.0.1:9876?q=x",
        "http://127.0.0.1:9876/#fragment",
    ] {
        let mut invalid = source.clone();
        invalid.endpoint = endpoint.into();
        assert!(invalid.ensure_valid().is_err(), "{endpoint}");
    }
    let mut invalid = source.clone();
    invalid.secret_key.clear();
    assert!(invalid.ensure_valid().is_err());
}
