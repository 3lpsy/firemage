use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothObjectKind as Kind, BluetoothValue as Value};
use firemage_hardware_types::{
    BluetoothAddressType, HardwareIdentity, HardwareLifetime, HardwareObservation,
};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
pub(crate) struct HostObject {
    pub id: Uuid,
    pub kind: Kind,
    pub connection: Uuid,
    pub properties: BTreeMap<String, Value>,
}
#[derive(Clone)]
pub struct BluetoothObservation {
    pub id: Uuid,
    pub epoch: Uuid,
    pub path: String,
    pub adapter: String,
    pub identity: HardwareIdentity,
    pub lifetime: HardwareLifetime,
    pub name: String,
}
impl BluetoothObservation {
    pub fn view(&self) -> HardwareObservation {
        HardwareObservation {
            id: self.id,
            revision: 1,
            identity: self.identity.clone(),
            name: self.name.clone(),
            lifetime: self.lifetime,
        }
    }
}
#[derive(Default)]
pub struct BluetoothInventory {
    pub(crate) epoch: Uuid,
    pub(crate) objects: BTreeMap<String, HostObject>,
    pub(crate) scope: super::AdapterScope,
}
impl BluetoothInventory {
    pub fn begin(&mut self, scope: super::AdapterScope) {
        self.clear();
        self.epoch = Uuid::new_v4();
        self.scope = scope;
    }
    /// Adapter addresses in use: the configured list, or the live canonical adapters.
    pub fn adapters(&self) -> Vec<String> {
        self.scope.addresses(&self.objects)
    }
    pub fn clear(&mut self) {
        self.objects.clear();
        self.epoch = Uuid::nil();
    }
    pub fn devices(&self) -> Vec<BluetoothObservation> {
        let adapters = self.adapters();
        let observations: Vec<_> = self
            .objects
            .iter()
            .filter_map(|(path, object)| self.observation(path, object, &adapters).ok())
            .collect();
        let mut counts = BTreeMap::new();
        for device in &observations {
            *counts.entry(&device.identity).or_insert(0) += 1;
        }
        observations
            .iter()
            .filter(|device| counts[&device.identity] == 1)
            .cloned()
            .collect()
    }
    pub fn ensure_current(&self, observation: &BluetoothObservation) -> Result<()> {
        ensure!(
            !self.epoch.is_nil()
                && self.epoch == observation.epoch
                && self
                    .devices()
                    .iter()
                    .any(|current| current.id == observation.id
                        && current.identity == observation.identity),
            "Bluetooth observation expired"
        );
        Ok(())
    }
    fn observation(
        &self,
        path: &str,
        object: &HostObject,
        adapters: &[String],
    ) -> Result<BluetoothObservation> {
        ensure!(object.kind == Kind::Device, "not a Bluetooth device");
        let adapter = object.path("Adapter")?;
        let parent = self
            .objects
            .get(adapter)
            .ok_or_else(|| anyhow::anyhow!("Bluetooth adapter unavailable"))?;
        ensure!(
            parent.kind == Kind::Adapter
                && adapters
                    .iter()
                    .any(|address| parent.string("Address").is_ok_and(|value| address == value)),
            "Bluetooth adapter unavailable"
        );
        let identity = HardwareIdentity::Bluetooth {
            adapter: parent.string("Address")?.into(),
            address: object.string("Address")?.into(),
            address_type: match object.string("AddressType")? {
                "public" => BluetoothAddressType::Public,
                "random" => BluetoothAddressType::Random,
                _ => anyhow::bail!("Bluetooth address type unsupported"),
            },
        };
        identity.ensure_valid()?;
        Ok(BluetoothObservation {
            id: object.id,
            epoch: self.epoch,
            path: path.into(),
            adapter: adapter.into(),
            identity,
            lifetime: if object.boolean("Paired") {
                HardwareLifetime::Durable
            } else {
                HardwareLifetime::Temporary
            },
            name: object
                .string("Name")
                .or_else(|_| object.string("Alias"))
                .unwrap_or("Bluetooth device")
                .into(),
        })
    }
    pub fn replace(&mut self, managed: ManagedObjects) -> Result<()> {
        ensure!(
            managed.len() <= 256 * 512 + 16,
            "Bluetooth inventory exceeds limit"
        );
        let mut next = BTreeMap::new();
        for (path, interfaces) in managed {
            if let Some((kind, properties)) =
                interfaces.into_iter().find_map(|(interface, values)| {
                    super::properties::kind(&interface).map(|kind| (kind, values))
                })
            {
                let properties = super::properties::filter(kind, properties)?;
                let id = self
                    .objects
                    .get(path.as_str())
                    .filter(|old| {
                        old.kind == kind && is_same_identity(&old.properties, &properties)
                    })
                    .map_or_else(Uuid::new_v4, |old| old.id);
                let connection = self
                    .objects
                    .get(path.as_str())
                    .filter(|old| {
                        old.id == id
                            && !(old.boolean("Connected")
                                && !matches!(
                                    properties.get("Connected"),
                                    Some(Value::Boolean(true))
                                ))
                    })
                    .map_or_else(Uuid::new_v4, |old| old.connection);
                next.insert(
                    path.to_string(),
                    HostObject {
                        id,
                        kind,
                        connection,
                        properties,
                    },
                );
            }
        }
        ensure!(
            next.values()
                .filter(|object| object.kind == Kind::Device)
                .count()
                <= 256,
            "Bluetooth device inventory exceeds limit"
        );
        self.objects = next;
        Ok(())
    }
    pub(crate) fn disconnect(&mut self, path: &str) {
        if let Some(object) = self.objects.get_mut(path)
            && object.kind == Kind::Device
        {
            object.connection = Uuid::new_v4();
            object
                .properties
                .insert("Connected".into(), Value::Boolean(false));
        }
    }
    pub(crate) fn remove(&mut self, path: &str) {
        self.objects.remove(path);
        loop {
            let stale: Vec<_> = self
                .objects
                .iter()
                .filter(|(_, object)| {
                    parent(object).is_some_and(|path| !self.objects.contains_key(path))
                })
                .map(|(path, _)| path.clone())
                .collect();
            if stale.is_empty() {
                break;
            }
            for path in stale {
                self.objects.remove(&path);
            }
        }
    }
}
pub(crate) fn parent(object: &HostObject) -> Option<&str> {
    let key = match object.kind {
        Kind::Adapter => return None,
        Kind::Device => "Adapter",
        Kind::Service => "Device",
        Kind::Characteristic => "Service",
        Kind::Descriptor => "Characteristic",
    };
    object.path(key).ok()
}
fn is_same_identity(old: &BTreeMap<String, Value>, new: &BTreeMap<String, Value>) -> bool {
    [
        "Address",
        "AddressType",
        "Paired",
        "Adapter",
        "Device",
        "Service",
        "Characteristic",
        "UUID",
    ]
    .iter()
    .all(|key| serde_json::to_vec(&old.get(*key)).ok() == serde_json::to_vec(&new.get(*key)).ok())
}
