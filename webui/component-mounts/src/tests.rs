use crate::*;
use serde_json::json;
fn spec() -> serde_json::Value {
    json!({"name":"mounted","mount_init":"managed-v1","mounts":[{"mount_id":"12345678-1234-1234-1234-123456789012","guest_path":"/workspace","direction":"vm-to-host","permissions":{"uid":1000,"gid":42,"file_mode":384,"directory_mode":448,"xattrs":["user.comment"]}}]})
}
#[test]
fn attachment_permissions_and_custom_init_survive_json_and_toml() {
    let original = spec();
    let mut value = original.clone();
    apply(&mut value, &from_spec(&original), true).unwrap();
    assert_eq!(value, original);
    let typed: firemage_wire::VmSpec = serde_json::from_value(value).unwrap();
    let toml = toml::to_string(&typed).unwrap();
    let restored: firemage_wire::VmSpec = toml::from_str(&toml).unwrap();
    assert_eq!(restored.mounts, typed.mounts);
    assert_eq!(restored.mount_init, typed.mount_init);
}

#[test]
fn read_only_one_way_choices_survive_form_and_named_export() {
    for direction in ["host-to-vm", "vm-to-host"] {
        let mut original = spec();
        original["mounts"][0]["direction"] = direction.into();
        original["mounts"][0]["read_only"] = true.into();
        let forms = from_spec(&original);
        assert!(forms[0].read_only);
        let mut value = original.clone();
        apply(&mut value, &forms, true).unwrap();
        assert_eq!(value, original);
        let typed: firemage_wire::VmSpec = serde_json::from_value(value).unwrap();
        let restored: firemage_wire::VmSpec =
            toml::from_str(&toml::to_string(&typed).unwrap()).unwrap();
        assert_eq!(typed.mounts, restored.mounts);
        let named: firemage_wire::ConfigMount = serde_json::from_value(json!({
            "name":"shared", "guest_path":"/workspace", "direction":direction, "read_only":true
        }))
        .unwrap();
        named.validate().unwrap();
        assert!(
            named
                .resolve("12345678-1234-1234-1234-123456789012".into())
                .read_only
        );
    }
}
#[test]
fn validates_all_destinations_and_permission_boundaries() {
    let mut forms = from_spec(&spec());
    forms.push(forms[0].clone());
    assert!(attachments(&forms).is_err());
    forms.pop();
    forms[0].guest_path = "/proc/files".into();
    assert!(attachments(&forms).is_err());
    forms[0].guest_path = "/workspace".into();
    forms[0].file_mode = "4755".into();
    assert!(attachments(&forms).is_err());
    forms[0].file_mode = "0644".into();
    forms[0].xattrs = "security.selinux".into();
    assert!(attachments(&forms).is_err());
    forms[0].xattrs.clear();
    forms[0].uid = "-1".into();
    assert!(attachments(&forms).is_err());
    forms[0].uid.clear();
    assert_eq!(attachments(&forms).unwrap()[0].permissions.uid, None);
}
#[test]
fn detaching_keeps_unrelated_vm_settings() {
    let mut value = spec();
    value["metadata"] = json!({"keep":true});
    apply(&mut value, &[], false).unwrap();
    assert_eq!(value["mounts"], json!([]));
    assert!(value.get("mount_init").is_none());
    assert_eq!(value["metadata"], json!({"keep":true}));
}

#[test]
fn attachment_editor_keeps_blocking_startup_in_json_and_toml() {
    let mut value = spec();
    let mut forms = from_spec(&value);
    assert_eq!(
        forms[0].startup,
        firemage_mount_types::MountStartup::Background
    );
    forms[0].startup = firemage_mount_types::MountStartup::Blocking;
    apply(&mut value, &forms, true).unwrap();
    assert_eq!(value["mounts"][0]["startup"], "blocking");
    let typed: firemage_wire::VmSpec = serde_json::from_value(value).unwrap();
    let text = toml::to_string(&typed).unwrap();
    let restored: firemage_wire::VmSpec = toml::from_str(&text).unwrap();
    assert_eq!(
        restored.mounts[0].startup,
        firemage_mount_types::MountStartup::Blocking
    );
}

#[test]
fn progress_labels_keep_active_boot_and_health_separate_from_next_boot() {
    use firemage_mount_types::{MountHealth, MountStartup, MountStatusAvailability, VmMountStatus};
    let mut view: VmMountStatus = serde_json::from_value(json!({
        "availability":"current", "phase":"active",
        "run_token":"11111111-1111-4111-8111-111111111111",
        "mounts":[{"mount_id":"project", "guest_path":"/workspace", "startup":"background",
            "boot_startup":"background", "run_token":"11111111-1111-4111-8111-111111111111",
            "binding_generation":7, "initial":"complete", "health":"disconnected",
            "completed_revision":12, "completed_at_ms":123, "error":null}]
    }))
    .unwrap();
    let row = Some(&view.mounts[0]);
    assert_eq!(
        progress::boot_label(Some(&view), row, MountStartup::Blocking),
        "Background"
    );
    assert_eq!(
        progress::next_boot_label(Some(&view), row, MountStartup::Blocking).as_deref(),
        Some("Next boot: Wait for initial sync")
    );
    assert_eq!(progress::sync_label(Some(&view), row), "Reconnecting");
    view.mounts[0].health = MountHealth::Healthy;
    assert_eq!(
        progress::sync_label(Some(&view), Some(&view.mounts[0])),
        "Ready"
    );
    view.availability = MountStatusAvailability::Stale;
    assert_eq!(
        progress::sync_label(Some(&view), Some(&view.mounts[0])),
        "Stale"
    );
    view.availability = MountStatusAvailability::Stopped;
    assert_eq!(
        progress::sync_label(Some(&view), Some(&view.mounts[0])),
        "Idle"
    );
    assert_eq!(
        progress::boot_label(Some(&view), None, MountStartup::Background),
        "Next boot: Background"
    );
}

#[test]
fn routine_sync_keeps_ready_but_initial_copy_and_failures_remain_visible() {
    use firemage_mount_types::{
        MountAttachmentStatus, MountHealth, MountInitialState, MountStatusAvailability,
        VmMountStatus,
    };
    let mut row: MountAttachmentStatus = serde_json::from_value(json!({
        "mount_id":"project", "guest_path":"/workspace", "startup":"background",
        "initial":"pending", "health":"syncing", "error":null
    }))
    .unwrap();
    let view = VmMountStatus {
        availability: MountStatusAvailability::Current,
        ..Default::default()
    };
    assert_eq!(progress::sync_label(Some(&view), Some(&row)), "Syncing");
    row.initial = MountInitialState::Complete;
    for health in [
        MountHealth::Healthy,
        MountHealth::Syncing,
        MountHealth::Healthy,
    ] {
        row.health = health;
        assert_eq!(progress::sync_label(Some(&view), Some(&row)), "Ready");
    }
    row.health = MountHealth::Retrying;
    assert_eq!(progress::sync_label(Some(&view), Some(&row)), "Retrying");
    row.health = MountHealth::Failed;
    assert_eq!(
        progress::sync_label(Some(&view), Some(&row)),
        "Needs attention"
    );
}

#[test]
fn known_changes_sync_but_routine_scans_remain_ready() {
    use firemage_mount_types::{SyncActivity, SyncPhase, VmMountStatus};
    let view: VmMountStatus = serde_json::from_value(json!({
        "availability":"current","phase":"active","run_token":"run",
        "mounts":[{"mount_id":"mount","guest_path":"/workspace","startup":"background",
            "run_token":"run","binding_generation":1,"initial":"complete","health":"syncing"}]
    }))
    .unwrap();
    let mut activity = SyncActivity {
        phase: SyncPhase::ScanningSource,
        ..Default::default()
    };
    let label = |activity: &SyncActivity| {
        sync_label_with_activity(Some(&view), view.mounts.first(), Some(activity))
    };
    assert_eq!(label(&activity), "Ready");
    activity.phase = SyncPhase::Applying;
    activity.operations_total = Some(4);
    activity.operations_completed = 2;
    assert_eq!(label(&activity), "Syncing");
    assert_eq!(
        progress_label(label(&activity), Some(&activity)),
        "Syncing (50%)"
    );
    activity.phase = SyncPhase::Committing;
    activity.operations_completed = 4;
    assert_eq!(
        progress_label(label(&activity), Some(&activity)),
        "Syncing (99%)"
    );
    activity.phase = SyncPhase::Complete;
    assert_eq!(label(&activity), "Ready");
}
