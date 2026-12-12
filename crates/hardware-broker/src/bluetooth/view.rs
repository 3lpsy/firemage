use super::{BluetoothAuthority, graph};
use anyhow::Result;
use firemage_hardware_bluetooth::BluetoothObject;
impl BluetoothAuthority {
    pub fn is_busy(&self, device: uuid::Uuid) -> bool {
        let Some(grant) = self.grants.iter().find(|grant| grant.device_id == device) else {
            return false;
        };
        let Ok(inventory) = self.inventory.read() else {
            return true;
        };
        let target = super::BluetoothTarget::resolve(&inventory, &grant.observation.path);
        target.is_ok_and(|target| self.backend.visibility(self.id, &target).busy)
    }
    pub(super) fn visible(&self) -> Result<Vec<BluetoothObject>> {
        let inventory = self
            .inventory
            .read()
            .map_err(|_| anyhow::anyhow!("Bluetooth inventory unavailable"))?;
        let filters = self
            .filters
            .lock()
            .map_err(|_| anyhow::anyhow!("Bluetooth discovery filters unavailable"))?;
        let hidden: std::collections::BTreeSet<_> = self
            .grants
            .iter()
            .filter(|grant| {
                filters
                    .get(&grant.observation.adapter)
                    .is_some_and(|filter| {
                        inventory
                            .objects
                            .get(&grant.observation.path)
                            .is_none_or(|object| !super::filter::is_match(object, filter))
                    })
            })
            .map(|grant| grant.device_id)
            .collect();
        let (mut objects, handles) = graph::graph(&inventory, &self.grants)?;
        drop(filters);
        drop(inventory);
        objects.retain(|object| {
            handles.get(&object.id).is_some_and(|resolved| {
                resolved
                    .device
                    .is_none_or(|device| !hidden.contains(&device))
            })
        });
        for object in &mut objects {
            let Some(target) = handles.get(&object.id) else {
                continue;
            };
            let visibility = self.backend.visibility(self.id, &target.target);
            // BlueZ's global cache may contain another connection's sample; use only this lease.
            object.properties.remove("Value");
            if let Some(value) = visibility.value {
                object.properties.insert(
                    "Value".into(),
                    firemage_hardware_bluetooth::BluetoothValue::Bytes(value),
                );
            }
            if object.properties.contains_key("Notifying") {
                object.properties.insert(
                    "Notifying".into(),
                    firemage_hardware_bluetooth::BluetoothValue::Boolean(visibility.notifying),
                );
            }
        }
        Ok(objects)
    }
}
