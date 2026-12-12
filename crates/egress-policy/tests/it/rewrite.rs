use firemage_egress_policy::{Decision, EgressPolicy, HttpProxy, HttpScheme};
use serde_json::{Value, json};

fn policy(rules: Value) -> EgressPolicy {
    serde_json::from_value(json!({ "http": { "rules": rules } })).unwrap()
}

fn http(policy: &EgressPolicy) -> &HttpProxy {
    policy.http.as_ref().unwrap()
}

#[test]
fn rewrites_need_an_exact_host_an_allow_rule_and_a_real_target() {
    let rewrite = |host: &str, target: &str, action: &str| {
        policy(json!([{"host": host, "rewrite_host": target, "action": action}])).validate()
    };
    assert!(rewrite("claude.cli.example.com", "cli.example.com", "allow").is_ok());
    assert!(rewrite("claude.cli.example.com", "192.0.2.10", "allow").is_ok());
    assert!(rewrite("*.cli.example.com", "cli.example.com", "allow").is_err());
    assert!(rewrite("claude.cli.example.com", "*.example.com", "allow").is_err());
    assert!(rewrite("claude.cli.example.com", "", "allow").is_err());
    assert!(rewrite("claude.cli.example.com", "cli.example.com", "deny").is_err());
}

#[test]
fn rewritten_rules_connect_to_the_real_host() {
    let policy = policy(json!([
        {"host": "claude.cli.example.com", "rewrite_host": "CLI.example.com"},
        {"host": "cli.example.com"},
    ]));
    let rules = &http(&policy).rules;
    assert_eq!(
        rules[0].upstream_host("claude.cli.example.com"),
        "cli.example.com"
    );
    assert_eq!(rules[1].upstream_host("cli.example.com"), "cli.example.com");
    let value = serde_json::to_value(&rules[1]).unwrap();
    assert!(value.get("rewrite_host").is_none());
}

#[test]
fn deny_rules_guard_the_real_host_behind_a_rewrite() {
    let policy = policy(json!([
        {"host": "claude.cli.example.com", "rewrite_host": "cli.example.com"},
        {"host": "cli.example.com", "action": "deny", "path_prefix": "/admin"},
    ]));
    let decide = |path: &str| {
        http(&policy).decide(
            HttpScheme::Https,
            "claude.cli.example.com",
            443,
            "GET",
            path,
            None,
        )
    };
    assert_eq!(decide("/v1"), Decision::Allow(0));
    assert_eq!(decide("/admin"), Decision::Deny(Some(1)));
    // A rewrite rule matches only the virtual host the guest asked for.
    assert_eq!(
        http(&policy).decide(
            HttpScheme::Https,
            "cli.example.com",
            443,
            "GET",
            "/v1",
            None
        ),
        Decision::Deny(None)
    );
}
