use super::*;
#[test]
fn policy_edits_preserve_advanced_vm_and_tls_settings() {
    let original = json!({"network":{"network":"restricted"},"files":[{"path":"input","content":"value"}],"egress":{"http":{"port":3128,"rules":[],"upstream_ca_pem":"private CA"},"tunnels":[]}});
    let mut draft = Draft::new(&original["egress"]);
    let mut rule = new_rule();
    rule["host"] = json!("api.example.com");
    rule["methods"] = json!("GET, POST");
    draft.rules.push(rule);
    let edited = draft.spec(&original).unwrap();
    assert_eq!(edited["files"], original["files"]);
    assert_eq!(edited["egress"]["http"]["upstream_ca_pem"], "private CA");
    assert_eq!(
        edited["egress"]["http"]["rules"][0]["methods"],
        json!(["GET", "POST"])
    );
}
#[test]
fn invalid_ports_and_paths_cannot_be_saved() {
    let mut draft = Draft::new(&json!({"http":{"rules":[]}}));
    draft.port = "0".into();
    assert!(draft.spec(&json!({"network":{}})).is_err());
    draft.port = "3128".into();
    let mut rule = new_rule();
    rule["host"] = json!("example.com");
    rule["path_prefix"] = json!("api");
    draft.rules.push(rule);
    assert!(draft.spec(&json!({"network":{}})).is_err());
}
#[test]
fn clearing_routes_removes_egress_without_changing_other_fields() {
    let original = json!({"name":"runner","egress":{"tunnels":[]}});
    assert_eq!(
        Draft::new(&original["egress"]).spec(&original).unwrap(),
        json!({"name":"runner"})
    );
}

#[test]
fn missing_credentials_identify_the_field_without_sending_an_invalid_policy() {
    let original = json!({"network":{}});
    let mut draft = Draft::new(&json!({"http":{"rules":[]}}));
    let mut rule = new_rule();
    rule["host"] = json!("api.example.com");
    rule["_headers"] = json!([{"name":"Authorization","value":{"secret":"","prefix":"Bearer "}}]);
    draft.rules.push(rule);
    assert_eq!(
        draft.spec(&original).unwrap_err(),
        "Choose a secret for injected header Authorization."
    );
    draft.rules[0]["_headers"][0]["value"]["secret"] = json!("service-token");
    draft.rules[0]["signing"] = json!({"kind":"hmac_sha256", "key":{"secret":""}});
    assert_eq!(
        draft.spec(&original).unwrap_err(),
        "Choose a secret for HMAC key."
    );
    draft.rules[0]["signing"]["key"]["secret"] = json!("signing-key");
    draft.upstream = json!({"url":"http://proxy.example.com", "password":{"secret":""}});
    assert_eq!(
        draft.spec(&original).unwrap_err(),
        "Choose a secret for upstream proxy password."
    );
    draft.upstream["password"]["secret"] = json!("proxy-password");
    assert!(draft.spec(&original).is_ok());
}

#[test]
fn deny_rules_drop_injection_and_empty_ports_and_methods_are_normalized() {
    let original = json!({"network":{}});
    let mut draft = Draft::new(&json!({"http":{"rules":[]}}));
    let mut rule = new_rule();
    rule["host"] = json!(" *.example.com ");
    rule["methods"] = json!("p*, get");
    rule["action"] = json!("deny");
    rule["_headers"] = json!([{"name":"Authorization","value":{"secret":"","prefix":"Bearer "}}]);
    draft.rules.push(rule);
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(saved["host"], "*.example.com");
    assert_eq!(saved["action"], "deny");
    assert_eq!(saved["methods"], json!(["P*", "GET"]));
    assert!(saved.get("port").is_none() && saved.get("headers").is_none());
    assert_eq!(rule_target(saved), "http(s)://*.example.com");
    draft.rules[0]["port"] = json!("8443");
    draft.rules[0]["scheme"] = json!("https");
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(
        (saved["port"].as_u64(), rule_target(saved).as_str()),
        (Some(8443), "https://*.example.com:8443")
    );
}

#[test]
fn upstream_timeout_is_optional_and_bounded() {
    let original = json!({"network":{}});
    let mut draft = Draft::new(&json!({"http":{"rules":[]}}));
    let mut rule = new_rule();
    rule["host"] = json!("api.example.com");
    draft.rules.push(rule);
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert!(saved.get("timeout_secs").is_none());
    draft.rules[0]["timeout_secs"] = json!("600");
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(saved["timeout_secs"], json!(600));
    let stored =
        json!({"http":{"rules":[{"host":"api.example.com","path_prefix":"/","timeout_secs":600}]}});
    let saved = &Draft::new(&stored).spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(saved["timeout_secs"], json!(600));
    for bad in ["0", "3601", "abc"] {
        draft.rules[0]["timeout_secs"] = json!(bad);
        assert_eq!(
            draft.spec(&original).unwrap_err(),
            "Upstream timeout must be between 1 and 3600 seconds.",
            "{bad}"
        );
    }
    draft.rules[0]["timeout_secs"] = json!("600");
    draft.rules[0]["action"] = json!("deny");
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert!(saved.get("timeout_secs").is_none());
}
