use firemage_egress_policy::{EgressPolicy, UpstreamRoute};
use serde_json::json;

#[test]
fn typed_routes_reject_ambiguous_deny_and_unresolved_transport_inputs() {
    for route in [
        json!({"mode":"default"}),
        json!({"mode":"direct"}),
        json!({"mode":"proxy","proxy":"my proxy"}),
    ] {
        let denied: EgressPolicy = serde_json::from_value(
            json!({"http":{"rules":[{"action":"deny","host":"example.com","upstream":route}]}}),
        )
        .unwrap();
        assert!(denied.validate().is_err());
    }
    for route in [
        json!(null),
        json!({"mode":"default"}),
        json!({"mode":"proxy","proxy":"id"}),
    ] {
        let unresolved: EgressPolicy = serde_json::from_value(
            json!({"http":{"rules":[{"host":"example.com","upstream":route}]}}),
        )
        .unwrap();
        assert!(unresolved.ensure_resolved_upstreams().is_err());
    }
    for invalid in [
        json!({"mode":"direct","proxy":"ignored"}),
        json!({"mode":"unknown"}),
        json!({"mode":"proxy","proxy":""}),
    ] {
        assert!(
            !serde_json::from_value::<UpstreamRoute>(invalid)
                .is_ok_and(|route| route.validate().is_ok())
        );
    }
    assert!(serde_json::from_value::<EgressPolicy>(json!({"inherit_upstream":false})).is_err());
}

#[test]
fn routes_deduplicate_and_map_references_without_touching_other_choices() {
    let mut policy: EgressPolicy = serde_json::from_value(json!({"http":{"rules":[
        {"host":"one.example","upstream":{"mode":"proxy","proxy":"a proxy"}},
        {"host":"two.example","upstream":{"mode":"proxy","proxy":"a proxy"}},
        {"host":"three.example","upstream":{"mode":"direct"}}]},
        "tunnels":[{"name":"db","listen_port":5432,"target_host":"database","target_port":5432,"upstream":{"mode":"proxy","proxy":"other"}}]})).unwrap();
    policy.validate().unwrap();
    assert_eq!(policy.proxy_references().len(), 2);
    policy
        .map_proxy_references(|proxy| Ok(format!("mapped-{proxy}")))
        .unwrap();
    assert!(policy.proxy_references().contains("mapped-a proxy"));
    assert_eq!(
        policy.http.as_ref().unwrap().rules[2].upstream,
        Some(UpstreamRoute::Direct)
    );
}
