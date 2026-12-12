use super::*;

#[test]
fn disabling_socks_preserves_draft_rules_and_omits_them_from_saved_policy() {
    let original = json!({"http":{"port":3128,"rules":[]},"tunnels":[],"socks":[{
        "action":"allow","transport":"tcp","destination":{"kind":"host","host":"example.com"},
        "ports":{"first":443,"last":443},"connection":{"route":{"mode":"direct"}},"allowed_ips":[]
    }]});
    let mut draft = Draft::new(&original);
    assert!(draft.socks_enabled);
    draft.socks_enabled = false;
    let saved = draft.policy().unwrap();
    assert_eq!(saved["socks"], json!([]));
    assert_eq!(draft.socks.len(), 1);
    assert!(!Draft::new(&saved).socks_enabled);
    draft.socks_enabled = true;
    assert_eq!(draft.policy().unwrap(), original);
}

#[test]
fn switching_tunnel_destinations_keeps_drafts_but_serializes_only_the_active_kind() {
    let original = json!({"tunnels":[{"name":"device", "listen_port":27015,
        "target_host":"device.example", "target_port":1234,
        "upstream":{"mode":"proxy", "proxy":"exit"}, "allowed_ips":["10.0.0.0/8"]}]});
    let mut draft = Draft::new(&original);
    set_destination(&mut draft.tunnels[0], true);
    assert!(
        draft
            .policy()
            .unwrap_err()
            .contains("Choose a host Unix socket")
    );
    draft.tunnels[0]["target_unix"] = json!("device-service");
    let saved = draft.policy().unwrap();
    assert_eq!(
        saved["tunnels"][0],
        json!({"name":"device", "listen_port":27015, "target_unix":"device-service"})
    );
    assert!(is_unix(&Draft::new(&saved).tunnels[0]));
    assert_eq!(
        destination_label(&saved["tunnels"][0]),
        "Host socket: device-service"
    );
    assert_eq!(draft.tunnels[0]["target_host"], "device.example");
    set_destination(&mut draft.tunnels[0], false);
    assert_eq!(draft.policy().unwrap(), original);
    set_destination(&mut draft.tunnels[0], true);
    assert_eq!(draft.policy().unwrap(), saved);
}

#[test]
fn saved_unix_tunnel_switches_to_an_explicit_tcp_connection() {
    let mut draft = Draft::new(&json!({"tunnels":[{
        "name":"device", "listen_port":27015, "target_unix":"device"
    }]}));
    set_destination(&mut draft.tunnels[0], false);
    draft.tunnels[0]["target_host"] = json!("device.example");
    let saved = draft.policy().unwrap();
    assert_eq!(
        saved["tunnels"][0]["connection"],
        json!({"route":{"mode":"direct"},"dns":"server"})
    );
    assert!(saved["tunnels"][0].get("target_unix").is_none());
}

#[test]
fn unix_grants_require_names_and_reserved_guest_ports_are_rejected() {
    let mut draft = Draft::new(
        &json!({"tunnels":[{"name":"device", "listen_port":27015, "target_unix":"device"}]}),
    );
    for name in [
        "",
        "/run/device.sock",
        "../device",
        "device/service",
        "has space",
    ] {
        draft.tunnels[0]["target_unix"] = json!(name);
        assert!(draft.policy().is_err(), "{name}");
    }
    draft.tunnels[0]["target_unix"] = json!("device");
    draft.tunnels[0]["listen_port"] = json!(1023);
    assert!(draft.policy().unwrap_err().contains("1024"));
    draft.tunnels[0]["listen_port"] = json!(1024);
    assert!(draft.policy().is_ok());
}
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

#[test]
fn routes_survive_edits_and_direct_keeps_destination_constraints() {
    let mut draft = Draft::new(&json!({"http":{"rules":[
        {"host":"a.example","path_prefix":"/","upstream":{"mode":"proxy","proxy":"p1"},"allowed_ips":["10.0.0.0/8"]},
        {"host":"b.example","path_prefix":"/","upstream":{"mode":"default"}}
    ]},"tunnels":[{"name":"db","listen_port":15432,"target_host":"db.example","target_port":5432,"upstream":{"mode":"proxy","proxy":"p2"},"allowed_ips":["10.2.0.0/16"]}]}));
    draft.rules[0]["upstream"] = json!({"mode":"direct"});
    let saved = draft.policy().unwrap();
    assert_eq!(saved["http"]["rules"][0]["upstream"]["mode"], "direct");
    assert_eq!(
        saved["http"]["rules"][0]["allowed_ips"],
        json!(["10.0.0.0/8"])
    );
    assert_eq!(saved["tunnels"][0]["upstream"]["proxy"], "p2");
    draft.rules[0]["action"] = json!("deny");
    assert!(
        draft.policy().unwrap()["http"]["rules"][0]
            .get("upstream")
            .is_none()
    );
    draft.rules.remove(0);
    assert_eq!(
        draft.policy().unwrap()["http"]["rules"][0]["upstream"]["mode"],
        "default"
    );
}

#[test]
fn websocket_toggle_roundtrips_and_deny_strips_preserved_draft() {
    let mut draft = Draft::new(
        &json!({"http":{"rules":[{"host":"api.example.com","path_prefix":"/","methods":["GET"],"allowed_ips":["203.0.113.0/24"],"upstream":{"mode":"direct"}}]}}),
    );
    assert!(!crate::websocket::is_enabled(&draft.rules[0]));
    draft.rules[0]["websocket"] = json!({"idle_timeout_secs":"600"});
    let saved = draft.policy().unwrap();
    assert_eq!(
        saved["http"]["rules"][0]["websocket"]["idle_timeout_secs"],
        600
    );
    assert_eq!(saved["http"]["rules"][0]["upstream"]["mode"], "direct");
    assert_eq!(
        saved["http"]["rules"][0]["allowed_ips"],
        json!(["203.0.113.0/24"])
    );
    assert!(crate::websocket::is_enabled(&Draft::new(&saved).rules[0]));
    draft.rules[0]["_websocket_disabled"] = json!(true);
    assert!(
        draft.policy().unwrap()["http"]["rules"][0]
            .get("websocket")
            .is_none()
    );
    assert_eq!(draft.rules[0]["websocket"]["idle_timeout_secs"], "600");
    draft.rules[0]["_websocket_disabled"] = json!(false);
    draft.rules[0]["action"] = json!("deny");
    let saved = draft.policy().unwrap();
    assert!(saved["http"]["rules"][0].get("websocket").is_none());
    assert!(
        saved["http"]["rules"][0]
            .get("_websocket_disabled")
            .is_none()
    );
    draft.rules[0]["action"] = json!("allow");
    for value in ["0", "9", "86401", "bad"] {
        draft.rules[0]["websocket"]["idle_timeout_secs"] = json!(value);
        assert!(
            draft
                .policy()
                .unwrap_err()
                .contains("WebSocket idle timeout")
        );
    }
}

/// The editor shows no client or rewrite fields yet, so saves must carry them through.
#[test]
fn client_scopes_and_host_rewrites_survive_saves() {
    let original = json!({"network":{}});
    let egress = json!({"http":{"rules":[{"host":"claude.cli.example.com","scheme":"https","path_prefix":"/","clients":["claude"],"rewrite_host":"cli.example.com"}]}});
    let mut draft = Draft::new(&egress);
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(saved["clients"], json!(["claude"]));
    assert_eq!(saved["rewrite_host"], "cli.example.com");
    draft.rules[0]["action"] = json!("deny");
    let saved = &draft.spec(&original).unwrap()["egress"]["http"]["rules"][0];
    assert_eq!(saved["clients"], json!(["claude"]));
    assert!(saved.get("rewrite_host").is_none());
}

#[test]
fn client_certificates_require_exact_https_destinations_and_are_removed_from_denies() {
    let mut draft = Draft::new(&json!({"http":{"rules":[]}}));
    let mut value = new_rule();
    value["host"] = json!("api.example.com");
    value["scheme"] = json!("https");
    value["client_identity"] = json!({"identity_id":"credential"});
    draft.rules.push(value);
    assert_eq!(
        draft.policy().unwrap()["http"]["rules"][0]["client_identity"]["identity_id"],
        "credential"
    );
    draft.rules[0]["host"] = json!("*.example.com");
    assert!(draft.policy().is_err());
    draft.rules[0]["host"] = json!("api.example.com");
    draft.rules[0]["scheme"] = json!("http");
    assert!(draft.policy().is_err());
    draft.rules[0]["action"] = json!("deny");
    assert!(draft.policy().unwrap()["http"]["rules"][0]["client_identity"].is_null());
}

#[test]
fn ordered_attachments_replace_remove_and_append_without_losing_order() {
    let mut spec = json!({"egress_policy":"legacy", "egress":{"http":{}}, "name":"vm"});
    assert_eq!(crate::attachment_ids(&spec), ["legacy"]);
    crate::set_policies(&mut spec, &["second".into(), "first".into()]);
    crate::append_policy(&mut spec, "second");
    crate::append_policy(&mut spec, "third");
    assert_eq!(spec["egress_policies"], json!(["second", "first", "third"]));
    assert!(spec.get("egress_policy").is_none() && spec.get("egress").is_none());
    crate::set_policies(&mut spec, &[]);
    assert_eq!(spec["egress_policies"], json!([]));
    assert_eq!(spec["name"], "vm");
}

#[test]
fn socks_rules_normalize_ports_preserve_connections_and_strip_denied_forwarding() {
    let mut row = crate::socks_rules::new_rule();
    row["destination"]["host"] = json!("api.example.com");
    row["ports"] = json!({"first":"443", "last":"445"});
    row["transport"] = json!("udp");
    row["connection"] = json!({"route":{"mode":"proxy","proxy":"11111111-1111-1111-1111-111111111111"},"dns":"proxy"});
    let mut draft = Draft::new(&json!({}));
    draft.socks.push(row.clone());
    draft.socks_enabled = true;
    let policy = draft.policy().unwrap();
    assert_eq!(policy["socks"][0]["ports"], json!({"first":443,"last":445}));
    assert_eq!(policy["socks"][0]["connection"], row["connection"]);
    assert!(!draft.http);
    draft.socks[0]["allowed_ips"] = json!("203.0.113.0/24");
    assert!(draft.policy().unwrap_err().contains("server DNS"));
    draft.socks[0]["action"] = json!("deny");
    let policy = draft.policy().unwrap();
    assert!(policy["socks"][0].get("connection").is_none());
    assert!(policy["socks"][0].get("allowed_ips").is_none());
    draft.socks[0]["ports"]["last"] = json!("442");
    assert!(draft.policy().is_err());
}

#[test]
fn listener_fields_validate_numbers_protocols_and_resource_bounds() {
    let mut listener = json!({"port":"1080","tcp":true,"udp":false,"limits":firemage_wire::SocksLimits::default()});
    listener["limits"]["connections"] = json!("32");
    let normalized = crate::validate_listener(&listener).unwrap();
    assert_eq!(normalized["port"], 1080);
    assert_eq!(normalized["limits"]["connections"], 32);
    listener["tcp"] = json!(false);
    assert!(crate::validate_listener(&listener).is_err());
    listener["udp"] = json!(true);
    listener["limits"]["flows_per_association"] = json!("65");
    assert!(crate::validate_listener(&listener).is_err());
    listener["limits"]["flows_per_association"] = json!("not a number");
    assert!(crate::validate_listener(&listener).is_err());
    assert_eq!(crate::validate_listener(&Value::Null).unwrap(), Value::Null);
}

#[test]
fn explicit_dns_survives_unrelated_edits_and_legacy_default_stays_unresolved() {
    let connection = json!({"route":{"mode":"proxy", "proxy":"11111111-1111-1111-1111-111111111111"},"dns":"server"});
    let mut draft = Draft::new(
        &json!({"http":{"rules":[{"host":"api.example.com","path_prefix":"/","connection":connection}]}}),
    );
    draft.rules[0]["methods"] = json!("get, post");
    assert_eq!(
        draft.policy().unwrap()["http"]["rules"][0]["connection"],
        connection
    );
    assert!(crate::upstream::connection(&json!({"upstream":{"mode":"default"}})).is_none());
    assert!(crate::upstream::connection(&json!({})).is_none());
}

#[test]
fn malformed_signing_settings_return_a_validation_error() {
    let mut input = new_rule();
    input["host"] = json!("example.com");
    input["signing"] = json!("invalid");
    assert_eq!(
        super::rule(&input).unwrap_err(),
        "Signing must be an object"
    );
}
