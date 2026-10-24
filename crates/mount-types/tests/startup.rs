use firemage_mount_types::{AttachmentDefinition, MountStartup};
use serde_json::json;

#[test]
fn old_attachments_default_to_background_without_changing_serialized_shape() {
    let old = json!({
        "mount_id": "project", "guest_path": "/workspace", "direction": "bidirectional",
        "permissions": {"uid": null, "gid": null, "file_mode": 420, "directory_mode": 493, "xattrs": []}
    });
    let attachment: AttachmentDefinition = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(attachment.startup, MountStartup::Background);
    assert_eq!(serde_json::to_value(&attachment).unwrap(), old);
    let mut blocking = attachment.clone();
    blocking.startup = MountStartup::Blocking;
    assert_eq!(
        serde_json::to_value(&blocking).unwrap()["startup"],
        "blocking"
    );
    assert!(blocking.is_data_binding_equal(&attachment));
    assert_eq!(blocking.data_binding(), attachment);
    blocking.permissions.directory_mode = 0o700;
    assert!(!blocking.is_data_binding_equal(&attachment));
    let mut invalid = old;
    invalid["startup"] = "wait-sometimes".into();
    assert!(serde_json::from_value::<AttachmentDefinition>(invalid).is_err());
}
