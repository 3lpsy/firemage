use firemage_egress_policy::EgressPolicy;
use serde_json::{Value, json};

fn policy(rules: Value) -> EgressPolicy {
    serde_json::from_value(json!({ "http": { "rules": rules } })).unwrap()
}

fn expanded(rules: Value) -> anyhow::Result<Value> {
    let mut policy = policy(rules);
    policy.expand_client_templates()?;
    Ok(serde_json::to_value(&policy.http.unwrap().rules)?)
}

fn secret(name: &str) -> Value {
    json!({ "secret": name, "prefix": "" })
}

#[test]
fn template_rules_expand_in_place_one_per_client() {
    let rules = expanded(json!([
        {"host": "first.example", "scheme": "https"},
        {
            "host": "git.example.com",
            "scheme": "https",
            "clients": ["claude", "codex"],
            "timeout_secs": 600,
            "headers": {"Authorization": {"secret": "forge-pat-{client}", "prefix": "token "}},
            "signing": {
                "kind": "aws_sigv4", "region": "garage", "service": "s3",
                "access_key": secret("access-{client}"),
                "secret_key": secret("secret-{client}"),
                "session_token": secret("session-{client}"),
            },
        },
        {"host": "git.example.com", "scheme": "https"},
    ]))
    .unwrap();
    let hosts: Vec<_> = rules
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["host"])
        .collect();
    assert_eq!(
        hosts,
        [
            "first.example",
            "git.example.com",
            "git.example.com",
            "git.example.com"
        ]
    );
    for (rule, label) in [(&rules[1], "claude"), (&rules[2], "codex")] {
        assert_eq!(rule["clients"], json!([label]));
        assert_eq!(rule["timeout_secs"], 600);
        assert_eq!(
            rule["headers"]["Authorization"],
            json!({"secret": format!("forge-pat-{label}"), "prefix": "token "})
        );
        let signing = &rule["signing"];
        for key in ["access_key", "secret_key", "session_token"] {
            let prefix = key.split('_').next().unwrap();
            assert_eq!(signing[key]["secret"], format!("{prefix}-{label}"));
        }
    }
    assert!(rules[3].get("clients").is_none());
    let hmac = expanded(json!([{
        "host": "api.example.com",
        "clients": ["claude"],
        "signing": {"kind": "hmac_sha256", "key": secret("hmac-{client}"), "header": "X-Sig"},
    }]))
    .unwrap();
    assert_eq!(hmac[0]["signing"]["key"]["secret"], "hmac-claude");
}

#[test]
fn expanded_policies_validate_and_expansion_is_idempotent() {
    let mut policy = policy(json!([
        {"host": "git.example.com", "scheme": "https", "clients": ["claude", "codex"],
         "headers": {"Authorization": secret("forge-pat-{client}")}},
        {"host": "plain.example.com", "headers": {"X-Literal": "{client}"}},
    ]));
    policy.expand_client_templates().unwrap();
    policy.validate().unwrap();
    let once = policy.clone();
    policy.expand_client_templates().unwrap();
    assert_eq!(policy, once);
    // A literal value is not a secret name and is left alone.
    assert_eq!(
        once.http.unwrap().rules[2].headers["X-Literal"],
        firemage_egress_policy::ValueSource::Literal("{client}".into())
    );
}

#[test]
fn malformed_templates_name_the_rule() {
    let header = |name: &str| json!({"Authorization": secret(name)});
    let cases = [
        (
            json!([{"host": "a.example"}, {"host": "b.example", "headers": header("pat-{client}")}]),
            "rule 2: {client} in a secret name needs clients",
        ),
        (
            json!([{"host": "a.example", "clients": ["claude"], "headers": header("pat-{user}")}]),
            "rule 1: secret names allow only the {client} placeholder",
        ),
        (
            json!([{"host": "a.example", "clients": ["claude", "claude"], "headers": header("pat-{client}")}]),
            "rule 1: duplicate client label",
        ),
        (
            json!([{"host": "a.example", "clients": ["Bad"], "headers": header("pat-{client}")}]),
            "rule 1: client labels",
        ),
    ];
    for (rules, expected) in cases {
        let error = expanded(rules).unwrap_err().to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn inline_proxy_credentials_expand_on_rules_and_fail_on_tunnels() {
    let upstream = json!({"mode": "inline", "proxy": {
        "url": "http://proxy.example:3128", "username": secret("user-{client}"), "password": secret("pass"),
    }});
    let rules =
        expanded(json!([{"host": "a.example", "clients": ["claude"], "upstream": upstream}]));
    assert_eq!(
        rules.unwrap()[0]["upstream"]["proxy"]["username"]["secret"],
        "user-claude"
    );
    let mut tunnel: EgressPolicy = serde_json::from_value(json!({"tunnels": [{
        "name": "ssh", "listen_port": 2222, "target_host": "git.example.com", "target_port": 22,
        "upstream": upstream,
    }]}))
    .unwrap();
    let error = tunnel.expand_client_templates().unwrap_err().to_string();
    assert!(
        error.contains("tunnel ssh: {client} in a secret name needs clients"),
        "{error}"
    );
}
