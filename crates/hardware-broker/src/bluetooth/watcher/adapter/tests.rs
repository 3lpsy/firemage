use super::{ensure_snapshot, resolve};
use crate::bluetooth::{AdapterScope, BluetoothInventory, inventory::HostObject};
use firemage_hardware_bluetooth::{BluetoothObjectKind, BluetoothValue};
use std::collections::BTreeMap;
use uuid::Uuid;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const ADDRESS: &str = "12:34:56:78:9A:BC";

fn adapter(inventory: &mut BluetoothInventory, path: &str, address: &str) {
    inventory.objects.insert(
        path.into(),
        HostObject {
            id: Uuid::new_v4(),
            kind: BluetoothObjectKind::Adapter,
            connection: Uuid::new_v4(),
            properties: BTreeMap::from([(
                "Address".into(),
                BluetoothValue::String(address.into()),
            )]),
        },
    );
}

#[test]
fn only_unique_configured_canonical_adapter_indices_are_accepted() {
    let mut inventory = BluetoothInventory::default();
    inventory.begin(AdapterScope::Only(vec![ADDRESS.into()]));
    assert!(resolve(&inventory, ADDRESS).is_err());
    adapter(&mut inventory, "/org/bluez/hci3", ADDRESS);
    assert_eq!(resolve(&inventory, ADDRESS).unwrap().index(), 3);
    assert!(resolve(&inventory, "AA:BB:CC:DD:EE:FF").is_err());
    adapter(&mut inventory, "/org/bluez/hci4", ADDRESS);
    assert!(resolve(&inventory, ADDRESS).is_err());
    for path in [
        "/adapter",
        "/org/bluez/hci03",
        "/org/bluez/hci65536",
        "/org/bluez/hci3/child",
        "/org/bluez/hci+3",
    ] {
        inventory.objects.clear();
        adapter(&mut inventory, path, ADDRESS);
        assert!(resolve(&inventory, ADDRESS).is_err(), "{path}");
    }
}

#[test]
fn adapter_recreation_and_daemon_restart_expire_the_observation() {
    let mut inventory = BluetoothInventory::default();
    inventory.begin(AdapterScope::Only(vec![ADDRESS.into()]));
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    let original = resolve(&inventory, ADDRESS).unwrap();
    assert_eq!(resolve(&inventory, ADDRESS).unwrap(), original);
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    let replaced = resolve(&inventory, ADDRESS).unwrap();
    assert_ne!(replaced, original);
    inventory.begin(AdapterScope::Only(vec![ADDRESS.into()]));
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    assert_ne!(resolve(&inventory, ADDRESS).unwrap(), replaced);
    inventory.clear();
    assert!(resolve(&inventory, ADDRESS).is_err());
}

#[test]
fn fresh_snapshot_only_confirms_the_same_mapping_without_restoring_removed_inventory() {
    let mut inventory = BluetoothInventory::default();
    inventory.begin(AdapterScope::Only(vec![ADDRESS.into()]));
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    let observation = resolve(&inventory, ADDRESS).unwrap();
    let snapshot = |path: &str, address: &str| {
        [(
            OwnedObjectPath::try_from(path.to_owned()).unwrap(),
            [(
                "org.bluez.Adapter1".into(),
                [(
                    "Address".into(),
                    OwnedValue::try_from(Value::from(address)).unwrap(),
                )]
                .into_iter()
                .collect(),
            )]
            .into_iter()
            .collect(),
        )]
        .into_iter()
        .collect()
    };
    ensure_snapshot(&observation, snapshot("/org/bluez/hci0", ADDRESS)).unwrap();
    assert!(ensure_snapshot(&observation, snapshot("/org/bluez/hci1", ADDRESS)).is_err());
    assert!(
        ensure_snapshot(
            &observation,
            snapshot("/org/bluez/hci0", "AA:BB:CC:DD:EE:FF")
        )
        .is_err()
    );
    inventory.remove("/org/bluez/hci0");
    ensure_snapshot(&observation, snapshot("/org/bluez/hci0", ADDRESS)).unwrap();
    assert!(resolve(&inventory, ADDRESS).is_err());
}

#[test]
fn every_canonical_adapter_is_in_scope_when_none_are_configured() {
    const OTHER: &str = "02:00:00:00:10:02";
    let mut inventory = BluetoothInventory::default();
    inventory.begin(AdapterScope::All);
    adapter(&mut inventory, "/org/bluez/hci1", OTHER);
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    adapter(&mut inventory, "/adapter", "AA:BB:CC:DD:EE:FF");
    assert_eq!(inventory.adapters(), [ADDRESS, OTHER]);
    assert_eq!(resolve(&inventory, OTHER).unwrap().index(), 1);
    assert!(resolve(&inventory, "AA:BB:CC:DD:EE:FF").is_err());
    inventory.begin(AdapterScope::Only(vec![OTHER.into()]));
    adapter(&mut inventory, "/org/bluez/hci0", ADDRESS);
    assert_eq!(inventory.adapters(), [OTHER]);
    assert!(resolve(&inventory, ADDRESS).is_err());
    assert!(AdapterScope::Only(Vec::new()).ensure_valid().is_err());
}
