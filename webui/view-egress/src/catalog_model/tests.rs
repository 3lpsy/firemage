use super::*;

#[test]
fn unix_destinations_display_host_socket_without_a_network_route() {
    let policy = json!({"policy":{"tunnels":[{"target_unix":"device"}]}});
    assert_eq!(upstream_label(&policy, &[]), "Host socket");
}
#[test]
fn catalog_policy_preserves_routes_and_stable_port() {
    let route = json!({"mode":"proxy","proxy":"11111111-1111-1111-1111-111111111111"});
    let input = policy_input(" review ", json!({"http":{"port":9999,"rules":[{"host":"api.example","path_prefix":"/","connection":{"route":route,"dns":"proxy"}}]},"tunnels":[]}), "", None).unwrap();
    assert_eq!(input["alias"], "review");
    assert_eq!(input["policy"]["http"]["port"], 3128);
    assert_eq!(
        input["policy"]["http"]["rules"][0]["connection"]["route"],
        route
    );
    let tunnels = json!({"tunnels":[]});
    assert!(policy_input("model_review", tunnels.clone(), "", None).is_err());
    assert!(policy_input("model_review", tunnels, "", Some("model_review")).is_ok());
}
#[test]
fn catalog_rows_summarize_distinct_routes_and_duplicate_them() {
    let policy = json!({"alias":"review","id":"p1","revision":4,"owner_id":"u1","vm_count":2,"vms":[{"id":"a"}],
        "policy":{"http":{"rules":[{"host":"a","upstream":{"mode":"proxy","proxy":"x1"}},{"host":"b","upstream":{"mode":"direct"}},{"host":"blocked","action":"deny"}]},"tunnels":[{"upstream":{"mode":"proxy","proxy":"x1"}}]}});
    assert_eq!(policy_summary(&policy), "3 HTTP rules · 1 tunnel");
    assert_eq!(
        policy_summary(&json!({"policy":{"tunnels":[{},{}]}})),
        "HTTP off · 2 tunnels"
    );
    let proxies = [json!({"id":"x1","alias":"authenticated-exit"})];
    assert_eq!(
        upstream_label(&policy, &proxies),
        "Direct, authenticated-exit"
    );
    assert_eq!(upstream_label(&policy, &[]), "Direct, Unavailable proxy");
    assert_eq!(
        upstream_label(&json!({"policy":{"tunnels":[{}]}}), &proxies),
        "Migration required"
    );
    assert_eq!(
        upstream_label(
            &json!({"policy":{"http":{"rules":[{"action":"deny"}]}}}),
            &proxies
        ),
        "None"
    );
    let copy = duplicate_source(&policy);
    assert_eq!(copy["alias"], "review-copy");
    assert_eq!(copy["policy"], policy["policy"]);
    for key in ["id", "revision", "owner_id", "vm_count", "vms"] {
        assert!(copy.get(key).is_none(), "{key} copied");
    }
    // The copy alias stays within the rule, with a fallback when nothing usable is left.
    let legacy = json!({"alias": "model review.v2", "policy": {}});
    assert_eq!(duplicate_source(&legacy)["alias"], "model-review-v2-copy");
    let unicode = json!({"alias": "ééé", "policy": {}});
    assert_eq!(duplicate_source(&unicode)["alias"], "policy-copy");
}
#[test]
fn references_include_inactive_vms() {
    let row = json!({"vms":[{"id":"a","state":"stopped"},{"id":"b","state":"running"}]});
    assert_eq!(usage(&row, "vm"), 2);
    assert_eq!(running(&row), 1);
}
