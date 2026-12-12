use crate::{UsbHost, resources::ensure_visible_interfaces};
use std::{fs, os::unix::fs::symlink, path::Path, sync::Arc};

pub(crate) fn fixture() -> (tempfile::TempDir, Arc<UsbHost>) {
    let temporary = tempfile::tempdir().unwrap();
    for path in ["bus/usb/devices", "bus/usb/drivers/usb", "devices"] {
        fs::create_dir_all(temporary.path().join(path)).unwrap();
    }
    let host = Arc::new(UsbHost {
        sysfs: temporary.path().into(),
        boot: uuid::Uuid::new_v4(),
        observations: Default::default(),
        is_fixture: true,
    });
    (temporary, host)
}

pub(crate) fn device(root: &Path, bus_id: &str, serial: Option<&str>, number: u16) {
    let directory = root.join("devices").join(bus_id);
    fs::create_dir(&directory).unwrap();
    symlink(&directory, root.join("bus/usb/devices").join(bus_id)).unwrap();
    symlink(root.join("bus/usb/drivers/usb"), directory.join("driver")).unwrap();
    let mut descriptors = vec![18, 1, 0, 2, 0, 0, 0, 64, 0x6b, 0x1d, 4, 1, 0, 1, 1, 2, 3, 1];
    descriptors.extend([9, 2, 18, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 0, 0xff, 0, 0, 0]);
    fs::write(directory.join("descriptors"), descriptors).unwrap();
    for (name, value) in [
        ("busnum", "3"),
        ("speed", "480"),
        ("idVendor", "1d6b"),
        ("idProduct", "0104"),
        ("bConfigurationValue", "0"),
        ("quirks", "0"),
    ] {
        fs::write(directory.join(name), value).unwrap();
    }
    fs::write(directory.join("devnum"), number.to_string()).unwrap();
    if let Some(serial) = serial {
        fs::write(directory.join("serial"), serial).unwrap();
    }
}

#[test]
fn duplicate_serials_are_temporary_and_replug_expires_observation() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("same-serial"), 2);
    let first = host.inventory().unwrap().devices.remove(0);
    assert!(first.is_durable);
    assert_eq!(
        host.inventory().unwrap().devices[0].observation,
        first.observation
    );
    device(temporary.path(), "3-2", Some("same-serial"), 3);
    assert!(
        host.inventory()
            .unwrap()
            .devices
            .iter()
            .all(|device| !device.is_durable)
    );
    fs::remove_file(temporary.path().join("bus/usb/devices/3-1")).unwrap();
    host.inventory().unwrap();
    fs::remove_dir_all(temporary.path().join("devices/3-1")).unwrap();
    device(temporary.path(), "3-1", Some("same-serial"), 4);
    let next = host
        .inventory()
        .unwrap()
        .devices
        .into_iter()
        .find(|device| device.key.bus_id == "3-1")
        .unwrap();
    assert_ne!(next.observation, first.observation);
    assert!(host.ensure_current(&first.key).is_err());
}

#[test]
fn usbmuxd_correlation_requires_exact_location_product_and_normalized_serial() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("000081100012345678901234"), 2);
    let location = (3 << 16) | 2;
    let serial = "00008110-0012345678901234";
    let key = host.usbmuxd_device(location, 0x0104, serial).unwrap();
    assert_eq!(key.bus_id, "3-1");
    assert!(host.usbmuxd_device(location + 1, 0x0104, serial).is_err());
    assert!(host.usbmuxd_device(location, 0x0105, serial).is_err());
    assert!(
        host.usbmuxd_device(location, 0x0104, "00008110-0012345678901235")
            .is_err()
    );
    assert!(!crate::usbmuxd::is_serial_match(
        "0123456789ABCDEF01234567",
        "01234567-89abcdef01234567"
    ));
    assert!(!crate::usbmuxd::is_serial_match(
        "0123456789ABCDEF01234567",
        "0123456-789ABCDEF01234567"
    ));
    device(temporary.path(), "3-2", Some("000081100012345678901234"), 2);
    assert!(host.usbmuxd_device(location, 0x0104, serial).is_err());
}

#[test]
fn changed_descriptor_or_untrusted_sysfs_link_never_reuses_a_pin() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", None, 2);
    let observation = host.inventory().unwrap().devices.remove(0);
    assert!(!observation.is_durable);
    let path = temporary.path().join("devices/3-1/descriptors");
    let mut descriptors = fs::read(&path).unwrap();
    descriptors[12] = 1;
    fs::write(path, descriptors).unwrap();
    assert!(host.ensure_current(&observation.key).is_err());
    fs::remove_file(temporary.path().join("bus/usb/devices/3-1")).unwrap();
    symlink("/tmp", temporary.path().join("bus/usb/devices/3-1")).unwrap();
    assert!(host.inventory().unwrap().devices.is_empty());
    assert!(host.ensure_current(&observation.key).is_err());
}

#[test]
fn physical_claim_is_exclusive_and_released_on_drop() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("serial"), 2);
    let key = host.inventory().unwrap().devices.remove(0).key;
    let claim = crate::resources::claim_lock(&host, &key).unwrap();
    assert!(crate::resources::claim_lock(&host, &key).is_err());
    drop(claim);
    crate::resources::claim_lock(&host, &key).unwrap();
}

#[test]
fn namespace_hidden_network_interfaces_and_unstable_counts_fail_closed() {
    ensure_visible_interfaces(4, 4, 2).unwrap();
    assert!(ensure_visible_interfaces(5, 5, 2).is_err());
    assert!(ensure_visible_interfaces(4, 5, 2).is_err());
    assert!(ensure_visible_interfaces(2, 2, 0).is_err());
}

#[test]
fn a_network_interface_brought_up_after_prepare_prevents_unbind() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("serial"), 2);
    let net = temporary.path().join("devices/3-1/net/eth0");
    fs::create_dir_all(&net).unwrap();
    fs::write(net.join("flags"), "0x0").unwrap();
    let key = host.inventory().unwrap().devices.remove(0).key;
    let pin = host.ensure_pin(&key).unwrap();
    let resources = crate::resources::ensure_idle(&host, &pin).unwrap();
    fs::write(net.join("flags"), "0x1").unwrap();
    assert!(
        crate::resources::ensure_still_idle(&host, &pin, &resources)
            .unwrap_err()
            .to_string()
            .contains("interface is active")
    );
    assert!(temporary.path().join("devices/3-1/driver").exists());
}

#[test]
fn group_writable_sysfs_attributes_are_not_trusted() {
    use std::os::unix::fs::PermissionsExt;
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("serial"), 2);
    let path = temporary.path().join("devices/3-1/descriptors");
    fs::set_permissions(path, fs::Permissions::from_mode(0o664)).unwrap();
    let inventory = host.inventory().unwrap();
    assert!(inventory.devices.is_empty());
    assert!(inventory.errors[0].contains("trusted owner and write permissions"));
}

#[test]
fn usbfs_snapshot_uses_cached_interval_and_exact_connection_speed() {
    let (temporary, host) = fixture();
    device(temporary.path(), "3-1", Some("serial"), 2);
    let key = host.inventory().unwrap().devices.remove(0).key;
    let device = temporary.path().join("devices/3-1");
    let interface = device.join("3-1:1.0");
    let endpoint = interface.join("ep_81");
    fs::create_dir_all(&endpoint).unwrap();
    fs::write(device.join("bConfigurationValue"), "1").unwrap();
    for (name, value) in [("bInterfaceNumber", "00"), ("bAlternateSetting", "1")] {
        fs::write(interface.join(name), value).unwrap();
    }
    for (name, value) in [
        ("bEndpointAddress", "81"),
        ("bmAttributes", "01"),
        ("bInterval", "0a"),
    ] {
        fs::write(endpoint.join(name), value).unwrap();
    }
    let snapshot = host.observe_usbfs_layout(&key).unwrap();
    assert_eq!(snapshot.intervals, vec![(0x81, 10)]);
    assert_eq!(snapshot.speed, 3);
    assert_eq!(snapshot.observed.alternates, vec![(0, 1)]);
    fs::write(endpoint.join("bInterval"), "100").unwrap();
    assert!(host.observe_usbfs_layout(&key).is_err());
    fs::write(endpoint.join("bInterval"), "01").unwrap();
    fs::write(device.join("devnum"), "3").unwrap();
    assert!(host.observe_usbfs_layout(&key).is_err());
}
