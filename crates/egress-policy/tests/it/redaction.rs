//! Literal header values, signing keys and proxy usernames never reach Debug output.
use firemage_egress_policy::{HttpRule, SigningConfig, UpstreamProxy, ValueSource};
use serde_json::json;

const SENTINEL: &str = "sentinel-0123456789abcdef";

#[test]
fn literal_values_never_print() {
    let literal = ValueSource::Literal(SENTINEL.into());
    let signing: SigningConfig = serde_json::from_value(json!({
        "kind": "aws_sigv4", "region": "us-east-1", "service": "s3",
        "access_key": SENTINEL, "secret_key": SENTINEL, "session_token": SENTINEL,
    }))
    .unwrap();
    let rule: HttpRule = serde_json::from_value(json!({
        "host": "api.example.test", "headers": {"authorization": SENTINEL},
    }))
    .unwrap();
    let proxy: UpstreamProxy = serde_json::from_value(json!({
        "url": "http://proxy.example.test:3128", "username": SENTINEL,
        "password": {"secret": "proxy-password"},
    }))
    .unwrap();
    for printed in [
        format!("{literal:?}"),
        format!("{signing:?}"),
        format!("{rule:?}"),
        format!("{proxy:?}"),
    ] {
        assert!(!printed.contains(SENTINEL), "{printed}");
    }
    assert!(
        format!("{proxy:?}").contains("proxy-password"),
        "secret names still print"
    );
}
