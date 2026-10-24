use super::super::normalize_attachment_ids;
use firemage_wire::VmSpec;
use serde_json::json;
fn spec() -> VmSpec {
    serde_json::from_value(json!({"name":"identity","attachments":[
        {"asset_id":"00000000-0000-4000-8000-000000000001","destination":"/workspace/a","install":"once"},
        {"asset_id":"00000000-0000-4000-8000-000000000002","destination":"/workspace/b"}
    ]})).unwrap()
}
#[test]
fn installation_identity_survives_reorder_but_rotates_on_changed_configuration_and_reattach() {
    let mut original = spec();
    normalize_attachment_ids(&mut original, None).unwrap();
    let first = original.attachments[0].attachment_id.clone();
    let mut reordered = original.clone();
    reordered.attachments.reverse();
    normalize_attachment_ids(&mut reordered, Some(&original)).unwrap();
    assert_eq!(reordered.attachments[1].attachment_id, first);
    let mut edited = original.clone();
    edited.attachments[0].destination = "/workspace/changed".into();
    normalize_attachment_ids(&mut edited, Some(&original)).unwrap();
    assert_ne!(edited.attachments[0].attachment_id, first);
    let previous = edited.clone();
    edited.attachments[0].destination = "/workspace/a".into();
    normalize_attachment_ids(&mut edited, Some(&previous)).unwrap();
    assert_ne!(edited.attachments[0].attachment_id, first);
    let mut detached = original.clone();
    detached.attachments.remove(0);
    let mut reattached = original.clone();
    reattached.attachments[0].attachment_id = None;
    normalize_attachment_ids(&mut reattached, Some(&detached)).unwrap();
    assert_ne!(reattached.attachments[0].attachment_id, first);
    let mut cloned = original.clone();
    normalize_attachment_ids(&mut cloned, None).unwrap();
    assert_ne!(cloned.attachments[0].attachment_id, first);
    let mut legacy = original.clone();
    for entry in &mut legacy.attachments {
        entry.attachment_id = None;
    }
    normalize_attachment_ids(&mut legacy, Some(&original)).unwrap();
    assert_eq!(legacy.attachments[0].attachment_id, first);
}
#[test]
fn duplicate_identity_is_rejected_before_configuration_rotates_it() {
    let mut original = spec();
    normalize_attachment_ids(&mut original, None).unwrap();
    let mut invalid = original.clone();
    invalid.attachments[1].attachment_id = original.attachments[0].attachment_id.clone();
    assert!(normalize_attachment_ids(&mut invalid, Some(&original)).is_err());
}
