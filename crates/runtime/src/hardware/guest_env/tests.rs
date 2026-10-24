use super::{Deliveries, sync::overlay};
use firemage_guest_control_protocol::HARDWARE_VARIABLES;
use firemage_wire::{HardwareEndpoints, VmSpec};
use serde_json::json;
use std::time::{Duration, Instant};

fn row(grants: serde_json::Value) -> firemage_orm::vm_hardware::Model {
    firemage_orm::vm_hardware::Model {
        vm_id: "vm".into(),
        owner_id: "owner".into(),
        desired: json!({ "grants": grants }).to_string(),
        endpoints: json!({"usbmuxd": 20001, "bluetooth": 20002}).to_string(),
        revision: 1,
        generation: 1,
        usbmuxd_id_high_water: 0,
        pending: false,
        error: None,
        updated_at_ms: 0,
    }
}
fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

#[test]
fn every_endpoint_variable_is_one_the_guest_accepts() {
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(20001),
        bluetooth: Some(20002),
    };
    let names = endpoints.environment().into_keys().collect::<Vec<_>>();
    assert_eq!(names.len(), HARDWARE_VARIABLES.len());
    assert!(
        names
            .iter()
            .all(|name| HARDWARE_VARIABLES.contains(&name.as_str()))
    );
}

#[test]
fn overlay_sets_granted_unsets_reserved_and_leaves_spec_names_alone() {
    let grant =
        json!([{"id": uuid::Uuid::new_v4(), "device": uuid::Uuid::new_v4(), "access": "usbmuxd"}]);
    let networked = json!({"name":"vm","network":{"network":"n","address":"10.0.0.2","mac":"02:00:00:00:00:02"}});
    let values = overlay(&spec(networked.clone()), Some(&row(grant.clone()))).unwrap();
    assert_eq!(
        values["USBMUXD_SOCKET_ADDRESS"].as_deref(),
        Some("tcp://gateway.firemage.internal:20001")
    );
    assert_eq!(values["DBUS_SYSTEM_BUS_ADDRESS"], None);
    let mut explicit = networked.clone();
    explicit["environment"] = json!({"USBMUXD_SOCKET_ADDRESS": "tcp://elsewhere:1"});
    let values = overlay(&spec(explicit), Some(&row(grant.clone()))).unwrap();
    assert_eq!(
        values.keys().collect::<Vec<_>>(),
        ["DBUS_SYSTEM_BUS_ADDRESS"]
    );
    // No managed network or no hardware row: nothing to inject.
    assert!(
        overlay(&spec(json!({"name":"vm"})), Some(&row(grant)))
            .unwrap()
            .is_empty()
    );
    assert!(overlay(&spec(networked), None).unwrap().is_empty());
}

#[test]
fn pushes_follow_identity_values_backoff_and_boot_seeds() {
    let mut deliveries = Deliveries::default();
    let now = Instant::now();
    let first = (10, "100".to_owned());
    let set = [(
        "USBMUXD_SOCKET_ADDRESS".to_owned(),
        Some("tcp://g:1".to_owned()),
    )]
    .into();
    let empty = Default::default();
    // A new VMM with nothing to send never pushes, before or after a seeded boot.
    assert!(!deliveries.is_push_due("vm", &first, &empty, now, false));
    assert!(deliveries.is_push_due("vm", &first, &set, now, false));

    // Failures back off from 10 s and log once; force skips the wait.
    assert!(deliveries.failed("vm", &first, now));
    assert!(!deliveries.is_push_due("vm", &first, &set, now, false));
    assert!(deliveries.is_push_due("vm", &first, &set, now, true));
    assert!(!deliveries.failed("vm", &first, now));
    let later = now + Duration::from_secs(19);
    assert!(!deliveries.is_push_due("vm", &first, &set, later, false));
    assert!(deliveries.is_push_due("vm", &first, &set, later + Duration::from_secs(1), false));

    deliveries.delivered("vm", &first, set.clone());
    assert!(!deliveries.is_push_due("vm", &first, &set, now, true));
    assert!(deliveries.is_push_due("vm", &first, &empty, now, false));

    // A restored or restarted VMM is unknown and gets the values again.
    let second = (11, "200".to_owned());
    assert!(deliveries.is_push_due("vm", &second, &set, now, false));

    // A seeded boot is adopted by the VMM that prepares it, so its first sync is quiet.
    let third = (12, "300".to_owned());
    deliveries.seed_boot("vm", set.clone());
    deliveries.adopt_boot("vm", &third);
    assert!(!deliveries.is_push_due("vm", &third, &set, now, false));
    deliveries.forget("vm");
    assert!(deliveries.is_push_due("vm", &third, &set, now, false));
}
