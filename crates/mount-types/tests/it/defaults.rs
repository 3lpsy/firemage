use firemage_mount_types::{MountDefinition, default_ignore_patterns};
use serde_json::json;

#[test]
fn omitted_ignores_use_defaults_but_explicit_empty_overrides() {
    let mut value = json!({"name":"project","source":{"kind":"local","path":"/workspace"}});
    let omitted: MountDefinition = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(omitted.ignore, default_ignore_patterns());
    assert_eq!(
        omitted.ignore,
        [
            ".git",
            "target",
            "node_modules",
            ".env",
            ".env.*",
            ".envrc",
            ".npmrc",
            ".netrc",
            ".ssh",
            ".aws"
        ]
    );
    value["ignore"] = json!([]);
    let explicit: MountDefinition = serde_json::from_value(value).unwrap();
    assert!(explicit.ignore.is_empty());
}

#[test]
fn old_mount_limits_load_without_reintroducing_archive_settings() {
    let value = json!({
        "name": "project", "source": {"kind":"local", "path":"/workspace"},
        "limits": {"max_history_bytes": 8589934592_u64, "max_history_revisions": 64, "max_streams": 4}
    });
    let mount: MountDefinition = serde_json::from_value(value.clone()).unwrap();
    mount.limits.ensure_valid().unwrap();
    assert_eq!(mount.limits.max_streams, 4);
    let saved = serde_json::to_value(mount).unwrap();
    assert!(saved["limits"].get("max_history_bytes").is_none());
    assert!(saved["limits"].get("max_history_revisions").is_none());
    let mut invalid = value;
    invalid["limits"]["max_streamz"] = json!(8);
    assert!(serde_json::from_value::<MountDefinition>(invalid).is_err());
}

#[test]
fn omitted_transfer_rate_uses_default_and_saved_overrides_survive() {
    let mut value = json!({"name":"project","source":{"kind":"local","path":"/workspace"}});
    for limits in [None, Some(json!({"max_streams": 4}))] {
        if let Some(limits) = limits {
            value["limits"] = limits;
        }
        let mount: MountDefinition = serde_json::from_value(value.clone()).unwrap();
        mount.limits.ensure_valid().unwrap();
        assert_eq!(mount.limits.max_bytes_per_second, 64 * 1024 * 1024);
    }
    for rate in [16 * 1024 * 1024, 128 * 1024 * 1024] {
        value["limits"]["max_bytes_per_second"] = json!(rate);
        let mount: MountDefinition = serde_json::from_value(value.clone()).unwrap();
        mount.limits.ensure_valid().unwrap();
        let saved = serde_json::to_value(mount).unwrap();
        let restored: MountDefinition = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.limits.max_bytes_per_second, rate);
    }
}
