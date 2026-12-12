use super::*;

#[test]
fn edits_preserve_unrelated_comments_client_data_and_omission() {
    let before = "# deployment\n[server]\nsession_ttl = 600 # seconds\n# Keep this issuer\noidc_issuer = 'https://identity.example.com'\n\n[client]\nserver = 'https://app.example.com'\n";
    let changed = set(before, "session_ttl", Some(json!(900))).unwrap();
    assert!(changed.contains("session_ttl = 900 # seconds"));
    assert!(changed.contains("# Keep this issuer\noidc_issuer = 'https://identity.example.com'"));
    assert!(changed.ends_with("[client]\nserver = 'https://app.example.com'\n"));
    let cleared = set(&changed, "session_ttl", None).unwrap();
    assert!(server(&cleared).unwrap().get("session_ttl").is_none());
}

#[test]
fn nested_routes_and_multiline_secret_drafts_round_trip() {
    let route = json!({"owner":"owner-id", "connection":{"route":{"mode":"proxy","proxy":"proxy-id"}, "dns":"server"}});
    let updated = set("[server]\n", "oidc_outbound", Some(route.clone())).unwrap();
    assert_eq!(server(&updated).unwrap()["oidc_outbound"], route);
    let secret = "first\nsecond\n";
    let updated = set(&updated, "oidc_client_secret", Some(json!(secret))).unwrap();
    assert_eq!(server(&updated).unwrap()["oidc_client_secret"], secret);
    assert!(set("[server\n", "session_ttl", Some(json!(900))).is_err());
}

#[test]
fn service_policy_optional_fields_remain_omitted() {
    let policy = serde_json::to_value(firemage_svcmap::ServiceMapHostPolicy::default()).unwrap();
    let changed = set("[server]\n", "service_map_policy", Some(policy)).unwrap();
    let parsed = server(&changed).unwrap();
    assert!(parsed["service_map_policy"].get("worker_uid").is_none());
    let restored: firemage_svcmap::ServiceMapHostPolicy =
        serde_json::from_value(parsed["service_map_policy"].clone()).unwrap();
    assert_eq!(restored, firemage_svcmap::ServiceMapHostPolicy::default());
}

#[test]
fn invalid_numeric_text_remains_visible_in_the_shared_draft() {
    let config = json!({"effective":{"session_ttl":600}});
    for invalid in ["", "-1", "18446744073709551616", "1.5"] {
        let changed = set(
            "[server]\nsession_ttl=600",
            "session_ttl",
            Some(json!(invalid)),
        )
        .unwrap();
        assert_eq!(server(&changed).unwrap()["session_ttl"], invalid);
        assert!(crate::editor::is_numeric_draft_invalid(&changed, &config));
    }
    assert!(!crate::editor::is_numeric_draft_invalid(
        "[server]\nsession_ttl=900",
        &config
    ));
}

#[test]
fn unrelated_edits_keep_secret_placeholders_and_clear_removes_them() {
    let source = "[server]\noidc_client_secret = '<redacted>'\nsession_ttl = 600\n";
    let updated = set(source, "session_ttl", Some(json!(900))).unwrap();
    assert_eq!(
        server(&updated).unwrap()["oidc_client_secret"],
        "<redacted>"
    );
    let cleared = set(&updated, "oidc_client_secret", None).unwrap();
    assert!(
        server(&cleared)
            .unwrap()
            .get("oidc_client_secret")
            .is_none()
    );
}
