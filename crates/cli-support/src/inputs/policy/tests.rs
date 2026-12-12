#![allow(unsafe_code)]
use super::PolicyArgs;
use firemage_wire::EgressPolicy;
use serde_json::json;

const CA: &str = "-----BEGIN CERTIFICATE-----\nca\n-----END CERTIFICATE-----\n";

fn forge_rule(label: &str, ips: serde_json::Value) -> serde_json::Value {
    json!({
        "host": "git.example.com",
        "connection": {"route":{"mode":"direct"}},
        "scheme": "https",
        "clients": [label],
        "allowed_ips": ips,
        "headers": {"Authorization": {"secret": format!("forge-pat-{label}"), "prefix": "token "}},
    })
}

#[test]
fn rule_flags_expand_client_templates() {
    let args = PolicyArgs {
        alias: Some("agents".into()),
        rules: vec![
            "* https://git.example.com/ clients=claude,codex Authorization=secret:forge-pat-{client}:token%20"
                .into(),
        ],
        ..Default::default()
    };
    let rules = args.file().unwrap().policy.http.unwrap().rules;
    let expected: Vec<firemage_wire::HttpRule> = serde_json::from_value(json!([
        forge_rule("claude", json!([])),
        forge_rule("codex", json!([])),
    ]))
    .unwrap();
    assert_eq!(rules, expected);
}

// The variable name is unique to this test: tests share the process environment.
#[test]
fn policy_files_read_like_manifest_entries() {
    unsafe { std::env::set_var("FM_POLICY_HOST", "git.example.com") };
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ca.pem"), CA).unwrap();
    let path = dir.path().join("egress.toml");
    std::fs::write(
        &path,
        r#"alias = "agents"
[policy.http]
allowed_ips = ["100.64.0.0/10"]
upstream_ca_pem = { file = "ca.pem" }
[[policy.http.rules]]
host = "${FM_POLICY_HOST}"
connection = { route = { mode = "direct" } }
scheme = "https"
clients = ["claude", "codex"]
headers = { Authorization = { secret = "forge-pat-{client}", prefix = "token " } }
"#,
    )
    .unwrap();
    let file = PolicyArgs {
        file: Some(path),
        ..Default::default()
    }
    .file()
    .unwrap();
    let ips = json!(["100.64.0.0/10"]);
    let expected: EgressPolicy = serde_json::from_value(json!({"http": {
        "upstream_ca_pem": CA,
        "rules": [forge_rule("claude", ips.clone()), forge_rule("codex", ips)],
    }}))
    .unwrap();
    assert_eq!(file.alias, "agents");
    assert_eq!(file.policy, expected);
}
