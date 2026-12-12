use super::*;

#[test]
fn host_versions_are_canonical_stable_and_cannot_supply_routes() {
    for version in ["0.36.0", "1.2.3", "18446744073709551615.0.0"] {
        ensure_release_version(version).unwrap();
    }
    for version in [
        "",
        "v1.2.3",
        "1.2",
        "01.2.3",
        "1.2.3-rc.1",
        "1.2.3+build",
        "1.2.3/../../latest",
        "1.2.3?token=x",
        "https://other.example.test",
        "18446744073709551616.0.0",
    ] {
        assert!(ensure_release_version(version).is_err());
    }
}

#[test]
fn latest_request_and_old_status_remain_compatible_without_url_inputs() {
    let latest: HostUpdateCheck = serde_json::from_str("{}").unwrap();
    assert!(latest.version.is_none());
    assert!(
        serde_json::from_str::<Option<HostUpdateCheck>>("null")
            .unwrap()
            .is_none()
    );
    assert_eq!(serde_json::to_value(latest).unwrap(), serde_json::json!({}));
    assert!(
        serde_json::from_str::<HostUpdateCheck>(r#"{"url":"https://other.example.test"}"#).is_err()
    );
    let status: HostUpdateStatus = serde_json::from_str(
        r#"{"available":false,"current_version":"0.36.0","last_update":null}"#,
    )
    .unwrap();
    assert!(status.blocked.is_empty());
    assert!(status.release_id.is_none());
    assert_eq!(status.current_version, "0.36.0");
}
