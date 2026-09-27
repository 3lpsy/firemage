use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamProxy, ValueSource,
};
use serde_json::json;
use std::time::Duration;

fn allow_rule(timeout_secs: Option<u32>) -> HttpRule {
    HttpRule {
        action: RuleAction::Allow,
        headers: Default::default(),
        signing: None,
        host: "api.example".into(),
        port: None,
        scheme: SchemeMatch::Https,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: Vec::new(),
        timeout_secs,
    }
}

fn policy_with(rule: HttpRule) -> EgressPolicy {
    EgressPolicy {
        http: Some(HttpProxy {
            port: 3128,
            rules: vec![rule],
            upstream_ca_pem: None,
        }),
        ..Default::default()
    }
}

#[test]
fn http_rule_timeout_defaults_to_120_and_is_bounded() {
    let rule = allow_rule(None);
    assert_eq!(rule.upstream_timeout(), Duration::from_secs(120));
    assert!(policy_with(rule).validate().is_ok());
    for secs in [0, 3601] {
        assert!(
            policy_with(allow_rule(Some(secs))).validate().is_err(),
            "{secs}"
        );
    }
    for secs in [1, 600, 3600] {
        let rule = allow_rule(Some(secs));
        assert_eq!(
            rule.upstream_timeout(),
            Duration::from_secs(u64::from(secs))
        );
        assert!(policy_with(rule).validate().is_ok(), "{secs}");
    }
}

#[test]
fn timeout_secs_is_absent_unless_set() {
    let rule: HttpRule = serde_json::from_value(json!({"host": "api.example"})).unwrap();
    assert_eq!(rule.timeout_secs, None);
    let value = serde_json::to_value(allow_rule(None)).unwrap();
    assert!(value.get("timeout_secs").is_none());
    let value = serde_json::to_value(allow_rule(Some(600))).unwrap();
    assert_eq!(value["timeout_secs"], json!(600));
    let rule: HttpRule = serde_json::from_value(value).unwrap();
    assert_eq!(rule.timeout_secs, Some(600));
}

#[test]
fn upstream_credentials_require_valid_secret_references() {
    let mut proxy = UpstreamProxy {
        url: "http://proxy.example:3128".into(),
        username: Some(ValueSource::Literal("user".into())),
        password: Some(ValueSource::Literal("plaintext-secret".into())),
        ca_pem: None,
    };
    assert!(proxy.validate().is_err());
    proxy.password = Some(ValueSource::Secret {
        secret: "password".into(),
        prefix: String::new(),
    });
    assert!(proxy.validate().is_ok());
    proxy.username = Some(ValueSource::Secret {
        secret: "../../another-owner".into(),
        prefix: String::new(),
    });
    assert!(proxy.validate().is_err());
    proxy.username = Some(ValueSource::Literal("user".into()));
    proxy.password = Some(ValueSource::Secret {
        secret: "password".into(),
        prefix: "plaintext-prefix".into(),
    });
    assert!(proxy.validate().is_err());
    proxy.password = Some(ValueSource::Secret {
        secret: "password".into(),
        prefix: String::new(),
    });
    for url in [
        "http://user:password@proxy.example",
        "http://proxy.example:0",
        "http://proxy.example/path",
        "file:///tmp/proxy",
    ] {
        proxy.url = url.into();
        assert!(proxy.validate().is_err(), "{url}");
    }
}
