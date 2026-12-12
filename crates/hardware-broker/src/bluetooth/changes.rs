use super::BluetoothAuthority;
use anyhow::Result;
use firemage_hardware_bluetooth::BluetoothEvent;
use std::collections::BTreeMap;
impl BluetoothAuthority {
    pub(crate) fn changed(&self) -> Result<()> {
        self.changed_advertisement(None)
    }
    pub(super) fn changed_advertisement(&self, advertisement: Option<&str>) -> Result<()> {
        self.ensure_current()?;
        let duplicate = self.duplicate_advertisement(advertisement);
        let graph = self.visible()?;
        let next: BTreeMap<_, _> = graph
            .into_iter()
            .map(|object| (object.path.clone(), object))
            .collect();
        let mut previous = self
            .previous
            .lock()
            .map_err(|_| anyhow::anyhow!("Bluetooth previous observations unavailable"))?;
        if let Some(events) = self
            .events
            .lock()
            .map_err(|_| anyhow::anyhow!("Bluetooth event stream unavailable"))?
            .as_ref()
        {
            let send = |event| {
                events
                    .try_send(event)
                    .map_err(|_| anyhow::anyhow!("Bluetooth event queue exceeded"))
            };
            for (path, object) in previous
                .iter()
                .filter(|(path, _)| !next.contains_key(*path))
            {
                send(BluetoothEvent::Removed {
                    path: path.clone(),
                    kind: object.kind,
                })?;
            }
            for (path, object) in &next {
                match previous.get(path) {
                    None => {
                        let mut added = object.clone();
                        added.properties = event_properties(object);
                        send(BluetoothEvent::Added(added))?;
                    }
                    Some(old)
                        if serde_json::to_vec(&event_properties(old))?
                            != serde_json::to_vec(&event_properties(object))?
                            || old.properties.contains_key("Value")
                                && !object.properties.contains_key("Value")
                            || duplicate.as_deref() == Some(object.id.as_str()) =>
                    {
                        let invalidated = old
                            .properties
                            .keys()
                            .filter(|key| !object.properties.contains_key(*key))
                            .cloned()
                            .collect();
                        send(BluetoothEvent::Properties {
                            path: path.clone(),
                            kind: object.kind,
                            values: event_properties(object),
                            invalidated,
                        })?;
                    }
                    _ => {}
                }
            }
        }
        *previous = next;
        Ok(())
    }
    fn duplicate_advertisement(&self, path: Option<&str>) -> Option<String> {
        let path = path?;
        let grant = self
            .grants
            .iter()
            .find(|grant| grant.observation.path == path)?;
        let duplicate = self
            .filters
            .lock()
            .ok()?
            .get(&grant.observation.adapter)
            .is_some_and(|filter| filter.duplicate_data);
        if duplicate {
            self.inventory
                .read()
                .ok()?
                .objects
                .get(path)
                .map(|object| object.id.simple().to_string())
        } else {
            None
        }
    }
}

// Inventory refreshes keep cached samples, but only raw signals emit characteristic Value.
fn event_properties(
    object: &firemage_hardware_bluetooth::BluetoothObject,
) -> BTreeMap<String, firemage_hardware_bluetooth::BluetoothValue> {
    let mut properties = object.properties.clone();
    if object.kind == firemage_hardware_bluetooth::BluetoothObjectKind::Characteristic {
        properties.remove("Value");
    }
    properties
}
