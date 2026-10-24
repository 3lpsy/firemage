use super::{BluetoothInventory, inventory::parent};
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::BluetoothObjectKind as Kind;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothDeviceTarget {
    pub path: String,
    pub id: Uuid,
    pub connection: Uuid,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothTarget {
    pub path: String,
    pub id: Uuid,
    pub kind: Kind,
    pub device: Option<BluetoothDeviceTarget>,
}
impl BluetoothTarget {
    pub(crate) fn resolve(inventory: &BluetoothInventory, path: &str) -> Result<Self> {
        let object = inventory
            .objects
            .get(path)
            .ok_or_else(|| anyhow::anyhow!("Bluetooth object unavailable"))?;
        let mut ancestor = (path, object);
        let mut device = None;
        for _ in 0..4 {
            if ancestor.1.kind == Kind::Device {
                device = Some(BluetoothDeviceTarget {
                    path: ancestor.0.into(),
                    id: ancestor.1.id,
                    connection: ancestor.1.connection,
                });
                break;
            }
            let Some(path) = parent(ancestor.1) else {
                break;
            };
            ancestor = (
                path,
                inventory
                    .objects
                    .get(path)
                    .ok_or_else(|| anyhow::anyhow!("Bluetooth ancestry unavailable"))?,
            );
        }
        ensure!(
            object.kind == Kind::Adapter || device.is_some(),
            "Bluetooth device ancestry unavailable"
        );
        Ok(Self {
            path: path.into(),
            id: object.id,
            kind: object.kind,
            device,
        })
    }
    pub(crate) fn is_current(&self, inventory: &BluetoothInventory) -> bool {
        Self::resolve(inventory, &self.path).is_ok_and(|current| current == *self)
    }
}
