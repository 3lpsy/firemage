use firemage_egress_policy::{Decision, EgressPolicy, HttpProxy, HttpScheme, is_client_label};
use serde_json::{Value, json};

fn proxy(rules: Value) -> HttpProxy {
    serde_json::from_value(json!({ "rules": rules })).unwrap()
}

fn decide(proxy: &HttpProxy, method: &str, client: Option<&str>) -> Decision {
    proxy.decide(
        HttpScheme::Https,
        "git.example.com",
        443,
        method,
        "/repo",
        client,
    )
}

#[test]
fn unlabelled_requests_match_only_rules_without_clients() {
    let policy = proxy(json!([
        {"host": "git.example.com", "clients": ["claude"]},
        {"host": "git.example.com"},
    ]));
    assert_eq!(decide(&policy, "GET", None), Decision::Allow(1));
    assert!(policy.is_connect_allowed("git.example.com", 443, None));
    let scoped = proxy(json!([{"host": "git.example.com", "clients": ["claude"]}]));
    assert_eq!(decide(&scoped, "GET", None), Decision::Deny(None));
    assert!(!scoped.is_connect_allowed("git.example.com", 443, None));
}

#[test]
fn labels_pick_the_first_rule_that_lists_them() {
    let policy = proxy(json!([
        {"host": "git.example.com", "clients": ["claude"]},
        {"host": "git.example.com", "clients": ["codex", "opencode"]},
        {"host": "git.example.com"},
    ]));
    assert_eq!(decide(&policy, "GET", Some("claude")), Decision::Allow(0));
    assert_eq!(decide(&policy, "GET", Some("opencode")), Decision::Allow(1));
    assert_eq!(decide(&policy, "GET", Some("other")), Decision::Allow(2));
    // A generic rule listed first wins for every label.
    let generic_first = proxy(json!([
        {"host": "git.example.com"},
        {"host": "git.example.com", "clients": ["claude"]},
    ]));
    assert_eq!(
        decide(&generic_first, "GET", Some("claude")),
        Decision::Allow(0)
    );
    let scoped = proxy(json!([{"host": "git.example.com", "clients": ["claude"]}]));
    assert!(scoped.is_connect_allowed("git.example.com", 443, Some("claude")));
    assert!(!scoped.is_connect_allowed("git.example.com", 443, Some("codex")));
}

#[test]
fn deny_rules_can_be_scoped_and_still_take_precedence() {
    let policy = proxy(json!([
        {"host": "git.example.com", "clients": ["claude"]},
        {"host": "*.example.com"},
        {"host": "git.example.com", "action": "deny", "methods": ["POST"], "clients": ["codex"]},
        {"host": "git.example.com", "action": "deny", "methods": ["DELETE"]},
    ]));
    assert_eq!(
        decide(&policy, "POST", Some("codex")),
        Decision::Deny(Some(2))
    );
    assert_eq!(decide(&policy, "POST", Some("claude")), Decision::Allow(0));
    assert_eq!(decide(&policy, "POST", None), Decision::Allow(1));
    assert_eq!(
        decide(&policy, "DELETE", Some("claude")),
        Decision::Deny(Some(3))
    );
}

#[test]
fn client_labels_are_validated_and_omitted_when_empty() {
    for label in ["claude", "codex-2", "0", &"a".repeat(32)] {
        assert!(is_client_label(label), "{label}");
    }
    for label in [
        "",
        "Claude",
        "-claude",
        "cla_ude",
        "cla ude",
        &"a".repeat(33),
    ] {
        assert!(!is_client_label(label), "{label:?}");
    }
    let validate = |clients: Value| {
        serde_json::from_value::<EgressPolicy>(json!({
            "http": {"rules": [{"host": "git.example.com", "clients": clients}]}
        }))
        .unwrap()
        .validate()
    };
    assert!(validate(json!(["claude", "codex"])).is_ok());
    assert!(validate(json!(["Claude"])).is_err());
    let many: Vec<String> = (0..17).map(|i| format!("c{i}")).collect();
    assert!(validate(json!(many)).is_err());
    let rule = &proxy(json!([{"host": "git.example.com"}])).rules[0];
    assert!(serde_json::to_value(rule).unwrap().get("clients").is_none());
}
