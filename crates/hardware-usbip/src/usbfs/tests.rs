use super::{
    UsbfsNodeIdentity,
    device::{DisconnectClaim, DriverIoctl},
};

fn node() -> UsbfsNodeIdentity {
    UsbfsNodeIdentity {
        boot: uuid::Uuid::new_v4(),
        path: "platform/dummy_hcd.0/usb3".into(),
        bus: 3,
        device: 1,
        inode: 7,
        filesystem: 2,
        descriptor_sha256: "ab".repeat(32),
    }
}

#[test]
fn saved_usbfs_nodes_reject_redirected_paths_and_invalid_addresses() {
    node().ensure_valid().unwrap();
    for path in [
        "",
        "/devices/usb3",
        "../usb3",
        "platform/./usb3",
        "platform//usb3",
        "usb3/",
        "usb3\n",
    ] {
        let mut saved = node();
        saved.path = path.into();
        assert!(saved.ensure_valid().is_err(), "{path}");
    }
    let mut saved = node();
    saved.device = 128;
    assert!(saved.ensure_valid().is_err());
    saved.device = 1;
    saved.descriptor_sha256 = "x".repeat(64);
    assert!(saved.ensure_valid().is_err());
}

#[test]
fn usbfs_root_ioctl_layout_matches_the_linux_x86_64_abi() {
    assert_eq!(std::mem::size_of::<DisconnectClaim>(), 264);
    assert_eq!(std::mem::offset_of!(DisconnectClaim, driver), 8);
    assert_eq!(std::mem::size_of::<DriverIoctl>(), 16);
    assert_eq!(std::mem::offset_of!(DriverIoctl, data), 8);
}

#[test]
fn userspace_owners_and_invalid_interface_sets_fail_before_any_ioctl() {
    use crate::DriverBinding;
    let binding = |interface, driver: Option<&str>| DriverBinding {
        interface: Some(interface),
        driver: driver.map(str::to_owned),
    };
    let good = binding(0, Some("cdc_acm"));
    super::device::ensure_bindings(&[good.clone(), binding(1, None)]).unwrap();
    for other in [
        binding(1, Some("usbfs")),
        binding(64, None),
        binding(0, None),
        binding(1, Some("../usb")),
    ] {
        assert!(super::device::ensure_bindings(&[good.clone(), other]).is_err());
    }
}

#[test]
fn saved_usbfs_node_pins_reject_changed_descriptors_and_reused_directories() {
    let (temporary, host) = crate::tests::fixture();
    crate::tests::device(temporary.path(), "3-1", Some("node"), 2);
    let pin = host.pin("3-1").unwrap();
    let saved = UsbfsNodeIdentity::capture(&host, &pin).unwrap();
    saved.pin(&host).unwrap();
    let descriptors = pin.path.join("descriptors");
    let original = std::fs::read(&descriptors).unwrap();
    let mut changed = original.clone();
    changed[12] += 1;
    std::fs::write(&descriptors, changed).unwrap();
    assert!(saved.pin(&host).is_err());
    std::fs::write(&descriptors, original).unwrap();
    let next = temporary.path().join("devices/3-2");
    std::fs::rename(&pin.path, &next).unwrap();
    std::os::unix::fs::symlink(&next, &pin.path).unwrap();
    assert!(saved.pin(&host).is_err());
}

#[test]
fn saved_usbfs_restoration_cannot_select_another_hub_or_invent_original_interfaces() {
    let (temporary, host) = crate::tests::fixture();
    crate::tests::device(temporary.path(), "3-1", Some("node"), 2);
    let key = host.inventory().unwrap().devices.remove(0).key;
    let mut parent = node();
    parent.boot = key.boot;
    let mut saved = super::SavedUsbfsDevice {
        key,
        port: super::UsbfsPortIdentity { parent, port: 1 },
        configuration: 1,
        alternates: vec![(0, 1)],
        bindings: vec![
            crate::DriverBinding {
                interface: None,
                driver: Some("usb".into()),
            },
            crate::DriverBinding {
                interface: Some(0),
                driver: Some("cdc_acm".into()),
            },
        ],
        repair: None,
    };
    saved.ensure_valid().unwrap();
    saved.key.bus = 4;
    saved.port.parent.bus = 4;
    saved.port.parent.path = "platform/dummy_hcd.0/usb4".into();
    assert!(saved.ensure_valid().is_err());
    saved.key.bus = 3;
    saved.port.parent.bus = 3;
    saved.port.parent.path = "platform/dummy_hcd.0/usb4".into();
    assert!(saved.ensure_valid().is_err());
    saved.port.parent.path = "platform/dummy_hcd.0/usb3".into();
    saved.port.port = 2;
    assert!(saved.ensure_valid().is_err());
    saved.port.port = 1;
    saved.alternates.push((1, 0));
    assert!(saved.ensure_valid().is_err());
    saved.alternates = vec![(0, 1)];
    saved.configuration = 0;
    assert!(saved.ensure_valid().is_err());
    saved.configuration = 1;
    saved.repair = Some(saved.key.clone());
    assert!(saved.ensure_valid().is_err());
    saved.repair.as_mut().unwrap().device += 1;
    saved.repair.as_mut().unwrap().inode += 1;
    saved.ensure_valid().unwrap();
    saved.repair.as_mut().unwrap().bus_id = "3-2".into();
    assert!(saved.ensure_valid().is_err());
}

#[test]
fn pending_replacement_repair_is_never_discarded_by_no_mutation_cleanup() {
    let (temporary, host) = crate::tests::fixture();
    crate::tests::device(temporary.path(), "3-1", Some("node"), 2);
    let key = host.inventory().unwrap().devices.remove(0).key;
    let mut parent = node();
    parent.boot = key.boot;
    let mut saved = super::SavedUsbfsDevice {
        key: key.clone(),
        port: super::UsbfsPortIdentity { parent, port: 1 },
        configuration: 0,
        alternates: vec![],
        bindings: vec![crate::DriverBinding {
            interface: None,
            driver: Some("usb".into()),
        }],
        repair: None,
    };
    std::fs::write(temporary.path().join("devices/3-1/devnum"), "3").unwrap();
    saved.repair = Some(host.inventory().unwrap().devices.remove(0).key);
    let mut prepared = super::PreparedUsbfsDevice {
        host: host.clone(),
        saved,
        port: None,
        device: None,
        is_mutated: false,
        resources: vec![],
        _lock: crate::resources::claim_lock(&host, &key).unwrap(),
    };
    // The synthetic tree has no usable parent hub: pending repair must fail, never report restored.
    assert!(prepared.prepare_restore().is_err());
    assert!(prepared.restore().is_err());
    assert!(prepared.saved().repair.is_some());
    prepared.saved.repair = None;
    prepared.prepare_restore().unwrap();
    prepared.restore().unwrap();
}
