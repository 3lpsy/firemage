use super::*;

#[test]
fn owner_updates_cannot_introduce_or_elevate_device_authority() {
    let grant = HardwareGrant {
        id: uuid::Uuid::new_v4(),
        device: uuid::Uuid::new_v4(),
        access: HardwareAccess::Device,
    };
    let previous = HardwareGrants {
        grants: vec![grant.clone()],
        recording: false,
    };
    let mut next = previous.clone();
    next.grants[0].access = HardwareAccess::Observe;
    next.recording = true;
    next.ensure_withdrawal_from(&previous).unwrap();
    assert!(previous.ensure_withdrawal_from(&next).is_err());
    next.grants[0].id = uuid::Uuid::new_v4();
    assert!(next.ensure_withdrawal_from(&previous).is_err());
    next.grants.clear();
    next.ensure_withdrawal_from(&previous).unwrap();
}

#[test]
fn identities_and_endpoint_reservations_are_strict() {
    assert!(ensure_bluetooth_address("11:22:33:44:55:66").is_ok());
    assert!(ensure_bluetooth_address("aa:22:33:44:55:66").is_err());
    assert!(
        HardwareIdentity::Usbmuxd {
            udid: "../../host".into()
        }
        .ensure_valid()
        .is_err()
    );
    assert!(
        HardwareEndpoints {
            usbmuxd: Some(12000),
            bluetooth: Some(12000)
        }
        .ensure_valid()
        .is_err()
    );
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(12000),
        bluetooth: Some(12001),
    };
    endpoints.ensure_valid().unwrap();
    assert_eq!(
        endpoints.environment()["USBMUXD_SOCKET_ADDRESS"],
        "tcp://gateway.firemage.internal:12000"
    );
    for method in HardwareMethod::ALL {
        let service = method.is_network_service();
        assert_eq!(endpoints.port(method).is_some(), service);
        assert_eq!(
            HardwareEndpoints::default().port_mut(method).is_some(),
            service
        );
    }
    endpoints
        .ensure_retains(&HardwareEndpoints::default())
        .unwrap();
    let mut moved = endpoints.clone();
    *moved.port_mut(HardwareMethod::Usbmuxd).unwrap() = Some(12002);
    assert!(moved.ensure_retains(&endpoints).is_err());
}

#[test]
fn granted_environment_keeps_values_only_for_granted_methods() {
    let endpoints = HardwareEndpoints {
        usbmuxd: Some(12000),
        bluetooth: Some(12001),
    };
    let grants = HardwareGrants {
        grants: vec![HardwareGrant {
            id: uuid::Uuid::new_v4(),
            device: uuid::Uuid::new_v4(),
            access: HardwareAccess::Observe,
        }],
        recording: false,
    };
    let values = endpoints.granted_environment(&grants);
    assert_eq!(values.len(), 2);
    assert_eq!(values["USBMUXD_SOCKET_ADDRESS"], None);
    assert_eq!(
        values["DBUS_SYSTEM_BUS_ADDRESS"].as_deref(),
        Some("tcp:host=gateway.firemage.internal,port=12001")
    );
    assert!(
        HardwareEndpoints::default()
            .granted_environment(&grants)
            .is_empty()
    );
}

#[test]
fn legacy_service_values_are_read_but_only_usbmuxd_is_written() {
    let identity: HardwareIdentity = serde_json::from_value(serde_json::json!({
        "kind": "ios", "udid": "00112233-44556677"
    }))
    .unwrap();
    identity.ensure_valid().unwrap();
    assert_eq!(identity.method(), HardwareMethod::Usbmuxd);
    assert_eq!(serde_json::to_value(&identity).unwrap()["kind"], "usbmuxd");
    let access: HardwareAccess = serde_json::from_str("\"ios-device\"").unwrap();
    assert_eq!(access, HardwareAccess::Usbmuxd);
    assert_eq!(serde_json::to_string(&access).unwrap(), "\"usbmuxd\"");
    assert!(!HardwareAccess::RawUsb.is_no_broader_than(access));
    assert!(!access.is_no_broader_than(HardwareAccess::RawUsb));
    assert!(!HardwareAccess::RawUsb.is_network_service());
    let endpoints: HardwareEndpoints =
        serde_json::from_str(r#"{"usb":12000,"bluetooth":null}"#).unwrap();
    assert_eq!(endpoints.port(HardwareMethod::Usbmuxd), Some(12000));
    assert_eq!(
        serde_json::to_string(&endpoints).unwrap(),
        r#"{"usbmuxd":12000,"bluetooth":null}"#
    );
    assert!(serde_json::from_str::<HardwareEndpoints>(r#"{"usb":1,"usbmuxd":2}"#).is_err());
}

#[test]
fn inventory_splits_by_access_method() {
    let observation = |identity| HardwareObservation {
        id: uuid::Uuid::new_v4(),
        revision: 1,
        identity,
        name: "device".into(),
        lifetime: HardwareLifetime::Durable,
    };
    let inventory = HardwareInventory {
        capabilities: Vec::new(),
        devices: Vec::new(),
        observations: vec![
            observation(HardwareIdentity::Usbmuxd {
                udid: "00112233-44556677".into(),
            }),
            observation(HardwareIdentity::RawUsb {
                vendor: 1,
                product: 2,
                serial: Some("serial".into()),
                descriptor_sha256: "ab".repeat(32),
                observation: None,
            }),
        ],
    };
    for method in [HardwareMethod::RawUsb, HardwareMethod::Usbmuxd] {
        let split = inventory.for_method(method);
        assert_eq!(split.observations.len(), 1);
        assert_eq!(split.observations[0].identity.method(), method);
    }
    assert!(
        inventory
            .for_method(HardwareMethod::Bluetooth)
            .observations
            .is_empty()
    );
}

#[test]
fn temporary_raw_identity_cannot_become_a_port_wildcard() {
    let mut identity = HardwareIdentity::RawUsb {
        vendor: 0x1d6b,
        product: 0x0104,
        serial: None,
        descriptor_sha256: "ab".repeat(32),
        observation: Some(uuid::Uuid::new_v4()),
    };
    identity.ensure_valid().unwrap();
    if let HardwareIdentity::RawUsb { observation, .. } = &mut identity {
        *observation = None;
    }
    assert!(identity.ensure_valid().is_err());
    if let HardwareIdentity::RawUsb { serial, .. } = &mut identity {
        *serial = Some("serial-1".into());
    }
    identity.ensure_valid().unwrap();
    assert_ne!(identity.method(), HardwareAccess::Usbmuxd.method());
}
