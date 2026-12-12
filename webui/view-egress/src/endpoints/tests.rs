use super::values;
use serde_json::json;

#[test]
fn endpoint_list_preserves_both_families_and_supports_older_servers() {
    let endpoints = json!({
        "endpoints": ["192.0.2.1:8080", "[fd30::1]:8080"],
        "endpoint": "192.0.2.1:8080"
    });
    assert_eq!(
        values(&endpoints, "endpoints", "endpoint"),
        ["192.0.2.1:8080", "[fd30::1]:8080"]
    );
    assert_eq!(
        values(
            &json!({"endpoint":"[fd30::1]:8080"}),
            "endpoints",
            "endpoint"
        ),
        ["[fd30::1]:8080"]
    );
    assert!(
        values(
            &json!({"endpoints":[],"endpoint":null}),
            "endpoints",
            "endpoint"
        )
        .is_empty()
    );
}
