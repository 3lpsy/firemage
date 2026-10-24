use firemage_egress_policy::{
    Decision, EgressPolicy, HttpProxy, HttpRule, HttpScheme, RuleAction, SchemeMatch, is_glob_match,
};

fn rule(host: &str, action: RuleAction) -> HttpRule {
    HttpRule {
        resolved: None,
        connection: None,
        client_identity: None,
        clients: Vec::new(),
        rewrite_host: None,
        websocket: None,
        upstream: None,
        action,
        headers: Default::default(),
        signing: None,
        host: host.into(),
        port: None,
        scheme: SchemeMatch::Any,
        methods: Vec::new(),
        path_prefix: "/".into(),
        allowed_ips: Vec::new(),
        timeout_secs: None,
    }
}

fn proxy(rules: Vec<HttpRule>) -> HttpProxy {
    HttpProxy {
        port: 3128,
        rules,
        upstream_ca_pem: None,
    }
}

#[test]
fn globs_match_any_run_of_characters_case_insensitively() {
    assert!(is_glob_match("*.github.com", "api.github.com"));
    assert!(is_glob_match("*.github.com", "a.b.GitHub.com"));
    assert!(!is_glob_match("*.github.com", "github.com"));
    assert!(!is_glob_match("*.github.com", "github.com.evil"));
    assert!(is_glob_match("*", "anything.example"));
    assert!(is_glob_match("P*", "PATCH") && is_glob_match("P*", "POST"));
    assert!(!is_glob_match("P*", "GET"));
    assert!(is_glob_match("api-*.*.example", "api-1.eu.example"));
    assert!(!is_glob_match("", "x") && is_glob_match("", ""));
}

#[test]
fn deny_rules_override_allow_rules_and_unmatched_hosts_are_denied() {
    let mut denied = rule("api.github.com", RuleAction::Deny);
    denied.methods = vec!["P*".into()];
    let proxy = proxy(vec![rule("*.github.com", RuleAction::Allow), denied]);
    let decide = |host: &str, method: &str| {
        proxy.decide(HttpScheme::Https, host, 443, method, "/repos", None)
    };
    assert_eq!(decide("raw.github.com", "GET"), Decision::Allow(0));
    assert_eq!(decide("api.github.com", "GET"), Decision::Allow(0));
    assert_eq!(decide("api.github.com", "POST"), Decision::Deny(Some(1)));
    assert_eq!(decide("notgithub.com", "GET"), Decision::Deny(None));
    // A default port follows the request scheme; HTTP on 80 passes, 8080 does not.
    assert_eq!(
        proxy.decide(HttpScheme::Http, "x.github.com", 80, "GET", "/", None),
        Decision::Allow(0)
    );
    assert_eq!(
        proxy.decide(HttpScheme::Http, "x.github.com", 8080, "GET", "/", None),
        Decision::Deny(None)
    );
    assert!(proxy.is_connect_allowed("api.github.com", 443, None));
    assert!(!proxy.is_connect_allowed("api.github.com", 8443, None));
    assert!(!proxy.is_connect_allowed("notgithub.com", 443, None));
}

#[test]
fn numeric_denials_compare_ip_identity_before_wildcard_allow() {
    let policy = proxy(vec![
        rule("*", RuleAction::Allow),
        rule("2001:db8::a", RuleAction::Deny),
        rule("192.0.2.9", RuleAction::Deny),
    ]);
    for host in [
        "2001:db8::a",
        "2001:0DB8:0:0:0:0:0:000A",
        "192.0.2.9",
        "::ffff:192.0.2.9",
        "::ffff:c000:209",
    ] {
        assert!(
            matches!(
                policy.decide(HttpScheme::Https, host, 443, "GET", "/", None),
                Decision::Deny(Some(_))
            ),
            "{host}"
        );
    }
    assert_eq!(
        policy.decide(HttpScheme::Https, "api.example", 443, "GET", "/", None),
        Decision::Allow(0)
    );
}

#[test]
fn scheme_and_explicit_port_narrow_a_rule() {
    let mut https_only = rule("example.com", RuleAction::Allow);
    https_only.scheme = SchemeMatch::Https;
    https_only.port = Some(8443);
    let proxy = proxy(vec![https_only]);
    assert_eq!(
        proxy.decide(HttpScheme::Https, "example.com", 8443, "GET", "/", None),
        Decision::Allow(0)
    );
    assert_eq!(
        proxy.decide(HttpScheme::Https, "example.com", 443, "GET", "/", None),
        Decision::Deny(None)
    );
    assert_eq!(
        proxy.decide(HttpScheme::Http, "example.com", 8443, "GET", "/", None),
        Decision::Deny(None)
    );
    assert!(proxy.is_connect_allowed("example.com", 8443, None));
    let mut deny_only = rule("example.com", RuleAction::Deny);
    deny_only.scheme = SchemeMatch::Https;
    assert!(!self::proxy(vec![deny_only]).is_connect_allowed("example.com", 443, None));
}

#[test]
fn rule_validation_accepts_patterns_and_rejects_deny_injection() {
    let validate = |rule: HttpRule| {
        EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            http: Some(proxy(vec![rule])),
            ..Default::default()
        }
        .validate()
    };
    for host in [
        "*",
        "*.example.com",
        "api-*.example.com",
        "10.0.0.1",
        "example.com",
    ] {
        assert!(validate(rule(host, RuleAction::Allow)).is_ok(), "{host}");
    }
    for host in ["", "*.", "-*.example.com", "exa mple.com", "a..b"] {
        assert!(validate(rule(host, RuleAction::Allow)).is_err(), "{host:?}");
    }
    let mut methods = rule("example.com", RuleAction::Allow);
    methods.methods = vec!["*".into(), "P*".into(), "GET".into()];
    assert!(validate(methods.clone()).is_ok());
    methods.methods = vec!["get".into()];
    assert!(validate(methods).is_err());
    let mut zero = rule("example.com", RuleAction::Allow);
    zero.port = Some(0);
    assert!(validate(zero).is_err());
    let mut deny = rule("example.com", RuleAction::Deny);
    deny.headers.insert(
        "Authorization".into(),
        firemage_egress_policy::ValueSource::Literal("x".into()),
    );
    assert!(validate(deny).is_err());
}

#[test]
fn serialized_rules_omit_defaults_and_accept_legacy_documents() {
    let legacy = serde_json::json!({"host":"api.example","port":443,"scheme":"https"});
    let rule: HttpRule = serde_json::from_value(legacy).unwrap();
    assert_eq!(
        (rule.action, rule.port, rule.scheme),
        (RuleAction::Allow, Some(443), SchemeMatch::Https)
    );
    let minimal: HttpRule = serde_json::from_value(serde_json::json!({"host":"*"})).unwrap();
    assert_eq!((minimal.port, minimal.scheme), (None, SchemeMatch::Any));
    let value = serde_json::to_value(&minimal).unwrap();
    assert!(value.get("action").is_none() && value.get("port").is_none());
    assert_eq!(value["scheme"], "any");
    let deny: HttpRule =
        serde_json::from_value(serde_json::json!({"host":"*","action":"deny"})).unwrap();
    assert_eq!(serde_json::to_value(&deny).unwrap()["action"], "deny");
}
