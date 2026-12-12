use firemage_egress_policy::EgressPolicy;
use serde_json::json;
fn policy(options: serde_json::Value) -> EgressPolicy {
    serde_json::from_value(json!({"http":{"rules":[{"host":"example.test","websocket":options}]}}))
        .unwrap()
}
#[test]
fn websocket_opt_in_defaults_and_validation() {
    let disabled = policy(serde_json::Value::Null);
    disabled.validate().unwrap();
    assert!(disabled.http.unwrap().rules[0].websocket.is_none());
    let mut enabled = policy(json!({}));
    enabled.validate().unwrap();
    assert_eq!(
        enabled.http.as_ref().unwrap().rules[0]
            .websocket
            .as_ref()
            .unwrap()
            .idle_timeout_secs,
        300
    );
    enabled.http.as_mut().unwrap().rules[0].methods = vec!["POST".into()];
    assert!(enabled.validate().is_err());
    enabled.http.as_mut().unwrap().rules[0].methods = vec!["G*".into()];
    enabled.validate().unwrap();
    enabled.http.as_mut().unwrap().rules[0].action = firemage_egress_policy::RuleAction::Deny;
    assert!(enabled.validate().is_err());
    for seconds in [0, 9, 86401] {
        assert!(
            policy(json!({"idle_timeout_secs":seconds}))
                .validate()
                .is_err()
        );
    }
    assert!(
        serde_json::from_value::<firemage_egress_policy::WebSocketOptions>(json!({"oops":1}))
            .is_err()
    );
}
#[test]
fn websocket_cannot_replace_handshake_headers_even_through_signing() {
    for name in [
        "Origin",
        "Sec-WebSocket-Key",
        "Connection",
        "Upgrade",
        "Host",
        "Content-Length",
        "Transfer-Encoding",
    ] {
        let mut policy = policy(json!({}));
        policy.http.as_mut().unwrap().rules[0].headers.insert(
            name.into(),
            firemage_egress_policy::ValueSource::Literal("value".into()),
        );
        assert!(policy.validate().is_err(), "{name}");
    }
    let mut policy = policy(json!({}));
    policy.http.as_mut().unwrap().rules[0].signing =
        Some(firemage_egress_policy::SigningConfig::HmacSha256 {
            key: firemage_egress_policy::ValueSource::Secret {
                secret: "key".into(),
                prefix: String::new(),
            },
            header: "Origin".into(),
            prefix: String::new(),
        });
    assert!(policy.validate().is_err());
}
