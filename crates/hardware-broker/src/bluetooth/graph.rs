use super::{
    BluetoothGrant,
    inventory::{BluetoothInventory, HostObject, parent},
};
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{
    BluetoothObject, BluetoothObjectKind as Kind, BluetoothValue as Value,
};
use firemage_hardware_types::HardwareAccess;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Resolved {
    pub host: String,
    pub kind: Kind,
    pub device: Option<uuid::Uuid>,
    pub access: HardwareAccess,
    pub target: super::BluetoothTarget,
}
pub(crate) fn graph(
    inventory: &BluetoothInventory,
    grants: &[BluetoothGrant],
) -> Result<(Vec<BluetoothObject>, BTreeMap<String, Resolved>)> {
    let mut allowed = BTreeMap::new();
    let mut counts = BTreeMap::<uuid::Uuid, usize>::new();
    for (path, object) in &inventory.objects {
        let matched = if object.kind == Kind::Adapter {
            grants
                .iter()
                .find(|grant| grant.observation.adapter == *path)
        } else {
            device(inventory, path, object)
                .and_then(|device| grants.iter().find(|grant| grant.observation.path == device))
                .filter(|grant| {
                    object.kind == Kind::Device || grant.access == HardwareAccess::Device
                })
        };
        if let Some(grant) = matched {
            let count = counts.entry(grant.device_id).or_default();
            *count += 1;
            ensure!(*count <= 513, "Bluetooth device graph exceeds limit");
            allowed.insert(path.clone(), (object, grant));
        }
    }
    let paths: BTreeMap<_, _> = allowed
        .keys()
        .map(|path| Ok((path.clone(), synthetic_path(inventory, path, 0)?)))
        .collect::<Result<_>>()?;
    let mut handles = BTreeMap::new();
    let mut graph = Vec::new();
    for (path, (object, grant)) in allowed {
        let mut properties = object.properties.clone();
        properties.retain(|_, value| match value {
            Value::Path(path) => {
                if let Some(mapped) = paths.get(path) {
                    *path = mapped.clone();
                    true
                } else {
                    false
                }
            }
            Value::Paths(values) => {
                *values = values
                    .iter()
                    .filter_map(|path| paths.get(path).cloned())
                    .collect();
                true
            }
            _ => true,
        });
        let id = object.id.simple().to_string();
        handles.insert(
            id.clone(),
            Resolved {
                host: path.clone(),
                kind: object.kind,
                device: (object.kind != Kind::Adapter).then_some(grant.device_id),
                access: grant.access,
                target: super::BluetoothTarget::resolve(inventory, &path)?,
            },
        );
        graph.push(BluetoothObject {
            id,
            path: paths[&path].clone(),
            kind: object.kind,
            properties,
        });
    }
    Ok((graph, handles))
}
fn device<'a>(
    inventory: &'a BluetoothInventory,
    path: &'a str,
    object: &'a HostObject,
) -> Option<&'a str> {
    let mut current = (path, object);
    let mut visited = BTreeSet::new();
    for _ in 0..4 {
        if !visited.insert(current.0) {
            return None;
        }
        if current.1.kind == Kind::Device {
            return Some(current.0);
        }
        let parent = parent(current.1)?;
        let next = inventory.objects.get(parent)?;
        let valid = matches!(
            (current.1.kind, next.kind),
            (Kind::Service, Kind::Device)
                | (Kind::Characteristic, Kind::Service)
                | (Kind::Descriptor, Kind::Characteristic)
        );
        if !valid {
            return None;
        }
        current = (parent, next);
    }
    None
}

fn synthetic_path(inventory: &BluetoothInventory, path: &str, depth: usize) -> Result<String> {
    ensure!(depth < 5, "Bluetooth ancestry exceeds limit");
    let object = inventory
        .objects
        .get(path)
        .ok_or_else(|| anyhow::anyhow!("Bluetooth object unavailable"))?;
    let id = object.id.simple();
    if object.kind == Kind::Adapter {
        return Ok(format!("/org/bluez/hci{id}"));
    }
    let ancestor = parent(object).ok_or_else(|| anyhow::anyhow!("Bluetooth parent unavailable"))?;
    let prefix = match object.kind {
        Kind::Device => "dev_",
        Kind::Service => "service",
        Kind::Characteristic => "char",
        Kind::Descriptor => "desc",
        Kind::Adapter => unreachable!(),
    };
    Ok(format!(
        "{}/{prefix}{id}",
        synthetic_path(inventory, ancestor, depth + 1)?
    ))
}
