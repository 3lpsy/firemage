use firemage_egress_policy::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, UpstreamProxy, ValueSource,
};
use serde_json::json;
use std::time::Duration;

fn allow_rule(timeout_secs: Option<u32>) -> HttpRule {
    HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: None,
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
        socks_listener: None,
        socks: Vec::new(),
        sources: Vec::new(),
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
        ca_secret: None,
        udp: None,
        delegated_dns_hosts: Default::default(),
        dns: firemage_egress_policy::DestinationDns::Proxy,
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

#[test]
fn credential_rules_without_a_scheme_are_flagged() {
    let mut rule = allow_rule(None);
    rule.headers
        .insert("Authorization".into(), ValueSource::Literal("x".into()));
    for (scheme, is_ok) in [
        (SchemeMatch::Https, true),
        (SchemeMatch::Http, true),
        (SchemeMatch::Any, false),
    ] {
        rule.scheme = scheme;
        let policy = policy_with(rule.clone());
        assert!(policy.validate().is_ok(), "any rules stay valid");
        assert_eq!(
            policy.ensure_explicit_credential_schemes().is_ok(),
            is_ok,
            "{scheme:?}"
        );
    }
    let mut plain = allow_rule(None);
    plain.scheme = SchemeMatch::Any;
    assert!(
        policy_with(plain)
            .ensure_explicit_credential_schemes()
            .is_ok()
    );
}

#[test]
fn credentials_go_over_plain_http_only_on_explicit_http_rules() {
    use firemage_egress_policy::HttpScheme;
    let mut rule = allow_rule(None);
    rule.scheme = SchemeMatch::Any;
    assert!(rule.is_credential_scheme(HttpScheme::Http));
    rule.headers
        .insert("Authorization".into(), ValueSource::Literal("x".into()));
    assert!(rule.is_credential_scheme(HttpScheme::Https));
    assert!(!rule.is_credential_scheme(HttpScheme::Http));
    rule.scheme = SchemeMatch::Http;
    assert!(rule.is_credential_scheme(HttpScheme::Http));
}

#[test]
fn credential_broker_port_cannot_be_used_by_http_or_tcp_listeners() {
    let mut policy = policy_with(allow_rule(None));
    policy.http.as_mut().unwrap().port = firemage_network_types::CREDENTIAL_BROKER_PORT;
    assert!(
        policy
            .validate()
            .unwrap_err()
            .to_string()
            .contains("credential broker")
    );
    let policy: EgressPolicy = serde_json::from_value(json!({
        "tunnels": [{"name":"collision", "listen_port":39022,
        "target_host":"git.example.test", "target_port":22}]
    }))
    .unwrap();
    assert!(
        policy
            .validate()
            .unwrap_err()
            .to_string()
            .contains("credential broker")
    );
}
