use firemage_wire::{SnapshotManifest, UpstreamRoute, VmSpec};
use serde_json::json;

#[test]
fn historical_snapshot_upstream_routes_decode_without_enabling_legacy_api_fields() {
    let spec = json!({"name":"old","egress":{"inherit_upstream":false,"http":{"rules":[
        {"host":"example.com"},{"host":"denied.example.com","action":"deny"}]},
        "tunnels":[{"name":"db","listen_port":5432,"target_host":"db.example","target_port":5432}]}});
    assert!(serde_json::from_value::<VmSpec>(spec.clone()).is_err());
    let mut document = json!({"version":1,"source_vm_name":"old","architecture":"x86_64","firecracker_version":"1.16.1",
        "spec":spec,"network":null,"gateway_mac":null,"files":{}});
    let decoded: SnapshotManifest = serde_json::from_value(document.clone()).unwrap();
    let policy = decoded.spec.egress.unwrap();
    assert_eq!(
        policy.http.as_ref().unwrap().rules[0].upstream,
        Some(UpstreamRoute::Direct)
    );
    assert!(policy.http.as_ref().unwrap().rules[1].upstream.is_none());
    assert_eq!(policy.tunnels[0].upstream, Some(UpstreamRoute::Direct));
    document["spec"]["egress"]["upstream"] = json!({"url":"http://legacy.example:3128"});
    let decoded: SnapshotManifest = serde_json::from_value(document.clone()).unwrap();
    assert!(matches!(
        decoded.spec.egress.unwrap().tunnels[0].upstream,
        Some(UpstreamRoute::Inline { .. })
    ));
    document["spec"]["egress"]["http"]["rules"][0]["upstream"] = json!({"mode":"direct"});
    assert!(serde_json::from_value::<SnapshotManifest>(document).is_err());
}

#[test]
fn snapshot_compatibility_rejects_invalid_legacy_and_modern_policy_fields() {
    let mut document = json!({"version":1,"source_vm_name":"old","architecture":"x86_64","firecracker_version":"1.16.1",
        "spec":{"name":"old","egress":{"inherit_upstream":false,"upstream":{"url":"file:///etc/passwd"},
            "http":{"rules":[{"host":"blocked.example","action":"deny"}]} }},
        "network":null,"gateway_mac":null,"files":{}});
    assert!(serde_json::from_value::<SnapshotManifest>(document.clone()).is_err());
    document["spec"]["egress"] = json!({"http":{"rules":[{"host":"example.com","upstream":{"mode":"direct","proxy":"unexpected"}}]}});
    assert!(serde_json::from_value::<SnapshotManifest>(document.clone()).is_err());
    document["spec"]["egress"]["http"]["rules"][0]["upstream"] = json!({"mode":"direct"});
    assert!(serde_json::from_value::<SnapshotManifest>(document).is_ok());
}
