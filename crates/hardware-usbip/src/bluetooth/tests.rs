use super::correlate;
use crate::tests::{device, fixture};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

fn adapter(root: &Path, parent: &Path, index: u16) -> PathBuf {
    let class = root.join("class/bluetooth");
    fs::create_dir_all(&class).unwrap();
    let path = parent.join("bluetooth").join(format!("hci{index}"));
    fs::create_dir_all(&path).unwrap();
    symlink(&class, path.join("subsystem")).unwrap();
    symlink(&path, class.join(format!("hci{index}"))).unwrap();
    path
}

fn usb(root: &Path, index: u16) -> PathBuf {
    device(root, "3-1", Some("adapter"), 2);
    let physical = root.join("devices/3-1");
    let interface = physical.join("3-1:1.0");
    fs::create_dir(&interface).unwrap();
    for (path, kind) in [(&physical, "usb_device"), (&interface, "usb_interface")] {
        fs::write(path.join("uevent"), format!("DEVTYPE={kind}\n")).unwrap();
        symlink(root.join("bus/usb"), path.join("subsystem")).unwrap();
    }
    adapter(root, &interface, index)
}

#[test]
fn usb_adapter_resolves_exact_observation_and_non_usb_ancestry_is_distinct() {
    let (temporary, host) = fixture();
    usb(temporary.path(), 7);
    let key = host.inventory().unwrap().devices.remove(0).key;
    assert_eq!(host.bluetooth_device(7).unwrap(), Some(key));
    assert!(host.bluetooth_device(8).is_err());
    adapter(
        temporary.path(),
        &temporary.path().join("devices/platform/serial0"),
        8,
    );
    assert_eq!(host.bluetooth_device(8).unwrap(), None);
}

#[test]
fn incomplete_or_untrusted_bluetooth_ancestry_never_means_non_usb() {
    let (temporary, host) = fixture();
    let path = usb(temporary.path(), 0);
    fs::remove_file(path.join("subsystem")).unwrap();
    assert!(host.bluetooth_device(0).is_err());
    symlink(
        temporary.path().join("class/bluetooth"),
        path.join("subsystem"),
    )
    .unwrap();
    fs::remove_file(temporary.path().join("devices/3-1/subsystem")).unwrap();
    assert!(host.bluetooth_device(0).is_err());
    symlink(
        temporary.path().join("bus/usb"),
        temporary.path().join("devices/3-1/subsystem"),
    )
    .unwrap();
    fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o775)).unwrap();
    assert!(host.bluetooth_device(0).is_err());
}

#[test]
fn lookup_rejects_replaced_adapter_links_and_changed_usb_identity() {
    let (temporary, host) = fixture();
    usb(temporary.path(), 0);
    let snapshot = correlate(&host, 0).unwrap();
    let path = temporary.path().join("devices/3-1/descriptors");
    let mut bytes = fs::read(&path).unwrap();
    bytes[12] ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert!(snapshot.ensure_current(&host).is_err());
    let snapshot = correlate(&host, 0).unwrap();
    let class = temporary.path().join("class/bluetooth/hci0");
    fs::remove_file(&class).unwrap();
    adapter(
        temporary.path(),
        &temporary.path().join("devices/platform/other"),
        0,
    );
    assert!(snapshot.ensure_current(&host).is_err());
    assert_eq!(host.bluetooth_device(0).unwrap(), None);
}

#[test]
fn outside_sysfs_and_excessive_ancestry_are_rejected() {
    let (temporary, host) = fixture();
    let class = temporary.path().join("class/bluetooth");
    fs::create_dir_all(&class).unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("hci0")).unwrap();
    symlink(outside.path().join("hci0"), class.join("hci0")).unwrap();
    assert!(host.bluetooth_device(0).is_err());
    let mut deep = temporary.path().join("devices");
    for _ in 0..65 {
        deep.push("nested");
    }
    adapter(temporary.path(), &deep, 1);
    assert!(host.bluetooth_device(1).is_err());
}
