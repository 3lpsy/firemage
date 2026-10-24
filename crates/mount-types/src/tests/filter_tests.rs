use crate::{GuestAttachmentConfig, MountDefinition};
use serde_json::json;

#[test]
fn legacy_definitions_and_guest_bindings_include_all_but_empty_stays_empty() {
    let value = json!({"name":"project","source":{"kind":"remote","endpoint_id":"source"}});
    let mut definition: MountDefinition = serde_json::from_value(value).unwrap();
    assert_eq!(definition.include, ["**"]);
    assert!(
        serde_json::to_value(&definition)
            .unwrap()
            .get("include")
            .is_none()
    );
    definition.include.clear();
    definition.ensure_valid().unwrap();
    let encoded = serde_json::to_value(&definition).unwrap();
    assert_eq!(encoded["include"], json!([]));
    assert!(
        serde_json::from_value::<MountDefinition>(encoded)
            .unwrap()
            .include
            .is_empty()
    );
    let mut binding: GuestAttachmentConfig = serde_json::from_value(json!({
        "attachment":{"mount_id":"project","guest_path":"/workspace"},
        "limits":crate::Limits::default()
    }))
    .unwrap();
    assert_eq!(binding.include, ["**"]);
    assert!(
        serde_json::to_value(&binding)
            .unwrap()
            .get("include")
            .is_none()
    );
    binding.include.clear();
    assert_eq!(
        serde_json::to_value(&binding).unwrap()["include"],
        json!([])
    );
}

#[test]
fn ordered_guest_filters_require_the_exact_semantic_marker() {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Legacy {
        attachment: crate::AttachmentDefinition,
        limits: crate::Limits,
        ignore: Vec<String>,
    }
    let mut binding: GuestAttachmentConfig = serde_json::from_value(json!({
        "attachment":{"mount_id":"project","guest_path":"/workspace"},
        "limits":crate::Limits::default(), "ignore":["ios/build"]
    }))
    .unwrap();
    let plain = serde_json::to_value(&binding).unwrap();
    assert!(plain.get("ordered_ignores").is_none());
    let legacy: Legacy = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(legacy.attachment, binding.attachment);
    assert_eq!(legacy.limits, binding.limits);
    assert_eq!(legacy.ignore, binding.ignore);
    let mut inconsistent = plain;
    inconsistent["ordered_ignores"] = json!(true);
    assert!(serde_json::from_value::<GuestAttachmentConfig>(inconsistent).is_err());

    for pattern in ["!ios/build/device-testing.zip", r"\!literal"] {
        binding.ignore = vec!["ios/build".into(), pattern.into()];
        let encoded = serde_json::to_value(&binding).unwrap();
        assert_eq!(encoded["ordered_ignores"], true);
        assert!(serde_json::from_value::<Legacy>(encoded.clone()).is_err());
        assert_eq!(
            serde_json::from_value::<GuestAttachmentConfig>(encoded.clone()).unwrap(),
            binding
        );
        let mut missing = encoded;
        missing.as_object_mut().unwrap().remove("ordered_ignores");
        assert!(serde_json::from_value::<GuestAttachmentConfig>(missing.clone()).is_err());
        missing["ordered_ignores"] = json!(false);
        assert!(serde_json::from_value::<GuestAttachmentConfig>(missing).is_err());
    }
    binding.ignore.clear();
    binding.include = vec!["!literal".into(), r"\!literal".into()];
    assert!(!binding.filter().is_ordered_ignore_required());
}
