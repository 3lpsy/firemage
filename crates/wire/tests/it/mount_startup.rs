use firemage_mount_types::MountStartup;
use firemage_wire::{ConfigMount, VmSpec, vm_changed_fields};
use serde_json::json;

#[test]
fn manifest_and_portable_mount_resolution_preserve_the_startup_choice() {
    let mut value = json!({"name":"project", "guest_path":"/workspace"});
    let omitted: ConfigMount = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        omitted.resolve("project".into()).startup,
        MountStartup::Background
    );
    value["startup"] = "blocking".into();
    let blocking: ConfigMount = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        blocking.resolve("project".into()).startup,
        MountStartup::Blocking
    );
    assert_eq!(
        serde_json::to_value(blocking).unwrap()["startup"],
        "blocking"
    );
    value["startup"] = "unknown".into();
    assert!(serde_json::from_value::<ConfigMount>(value).is_err());
}

#[test]
fn startup_preferences_classify_separately_from_data_and_mixed_changes() {
    let before: VmSpec = serde_json::from_value(json!({
        "name":"vm", "mounts":[{"mount_id":"project", "guest_path":"/workspace"}]
    }))
    .unwrap();
    let mut after = before.clone();
    after.mounts[0].startup = MountStartup::Blocking;
    let fields = vm_changed_fields(&before, &after).unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].field, "mounts.startup");
    assert!(!fields[0].requires_restart);
    after.name = "renamed".into();
    assert_eq!(
        vm_changed_fields(&before, &after)
            .unwrap()
            .iter()
            .map(|field| field.field.as_str())
            .collect::<Vec<_>>(),
        ["mounts.startup", "name"]
    );
    after.mounts[0].guest_path = "/different".into();
    let fields = vm_changed_fields(&before, &after).unwrap();
    assert!(fields.iter().any(|field| field.field == "mounts"));
    assert!(!fields.iter().any(|field| field.field == "mounts.startup"));
}
