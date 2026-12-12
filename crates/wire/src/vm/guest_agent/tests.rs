use crate::VmSpec;
use serde_json::json;

fn spec(extra: serde_json::Value) -> VmSpec {
    let mut value = json!({"name":"guest","rootfs":{"kind":"oci","image":"example/guest:1"}});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

#[test]
fn guest_agent_is_optional_and_changes_only_after_restart() {
    let original = spec(json!({}));
    assert!(!original.is_guest_agent_enabled());
    assert!(!original.is_provisioned());
    assert!(!original.is_guest_agent_injected());
    assert!(
        serde_json::to_value(&original)
            .unwrap()
            .get("guest_agent")
            .is_none()
    );
    let enabled = spec(json!({"guest_agent":true}));
    enabled.validate().unwrap();
    assert!(enabled.is_guest_agent_enabled());
    assert!(enabled.is_provisioned());
    assert!(enabled.is_guest_agent_injected());
    assert_eq!(
        crate::vm_changed_fields(&original, &enabled).unwrap(),
        [crate::VmChangedField {
            field: "guest_agent".into(),
            requires_restart: true,
        }]
    );
    let external =
        spec(json!({"guest_agent":true,"socket":"/vm.sock","security":{"mode":"external"}}));
    assert!(
        external
            .validate()
            .unwrap_err()
            .to_string()
            .contains("guest agent")
    );
}

#[test]
fn features_enable_the_helper_with_reasons_and_only_needed_services() {
    for (extra, reason, resident) in [
        (json!({"web_terminal":{}}), "Terminal sessions", true),
        (
            json!({"mounts":[{"mount_id":"11111111-1111-4111-8111-111111111111","guest_path":"/workspace"}]}),
            "Synchronized folders",
            true,
        ),
        (
            json!({"mount_init":"managed-v1"}),
            "Managed mount initialization",
            true,
        ),
        (
            json!({"kind":"persistent","volumes":[{"name":"cache","size_mib":64,"guest_path":"/cache"}]}),
            "Persistent volumes",
            false,
        ),
        (
            json!({"network":{"network":"22222222-2222-4222-8222-222222222222","address6":"fd77::2","mac":"02:00:00:00:00:02"}}),
            "IPv6 network setup",
            false,
        ),
    ] {
        let mut vm = spec(extra);
        vm.validate().unwrap();
        assert!(vm.is_guest_agent_required());
        assert!(vm.is_guest_agent_enabled());
        assert!(vm.is_guest_agent_injected());
        assert_eq!(vm.guest_agent_reasons(), [reason]);
        assert_eq!(vm.is_provisioned(), resident);
        vm.rootfs = Some(crate::Asset::Local {
            path: "/disk.ext4".into(),
        });
        assert!(vm.is_guest_agent_enabled());
        assert!(!vm.is_guest_agent_injected());
        assert_eq!(vm.guest_agent_path(), crate::GUEST_AGENT_PATH);
    }
}

#[test]
fn first_resident_feature_needs_restart_but_preprovisioned_services_change_live() {
    let mount =
        json!([{"mount_id":"11111111-1111-4111-8111-111111111111","guest_path":"/workspace"}]);
    for (field, feature) in [("web_terminal", json!({})), ("mounts", mount)] {
        for initial in [
            json!({}),
            json!({"network":{"network":"22222222-2222-4222-8222-222222222222","address6":"fd77::2","mac":"02:00:00:00:00:02"}}),
            json!({"guest_agent":true}),
            json!({"mount_init":"managed-v1"}),
        ] {
            let before = spec(initial.clone());
            let mut updated = initial;
            updated[field] = feature.clone();
            let after = spec(updated);
            assert_eq!(
                crate::vm_changed_fields(&before, &after).unwrap(),
                [crate::VmChangedField {
                    field: field.into(),
                    requires_restart: !before.is_provisioned(),
                }],
            );
            // Removing a service can use the current control process until the next boot.
            assert_eq!(
                crate::vm_changed_fields(&after, &before).unwrap(),
                [crate::VmChangedField {
                    field: field.into(),
                    requires_restart: false,
                }],
            );
        }
    }
}
