use super::inventory::HostObject;
use anyhow::{Result, ensure};
use firemage_hardware_bluetooth::{BluetoothObjectKind as Kind, BluetoothValue as Value};
use std::collections::{BTreeMap, HashMap};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub(crate) fn kind(interface: &str) -> Option<Kind> {
    Some(match interface {
        "org.bluez.Adapter1" => Kind::Adapter,
        "org.bluez.Device1" => Kind::Device,
        "org.bluez.GattService1" => Kind::Service,
        "org.bluez.GattCharacteristic1" => Kind::Characteristic,
        "org.bluez.GattDescriptor1" => Kind::Descriptor,
        _ => return None,
    })
}
pub(crate) fn filter(
    kind: Kind,
    values: HashMap<String, OwnedValue>,
) -> Result<BTreeMap<String, Value>> {
    ensure!(values.len() <= 128, "Bluetooth property count exceeded");
    let mut result = BTreeMap::new();
    for (name, value) in values {
        let value = match (kind, name.as_str()) {
            (
                Kind::Adapter | Kind::Device,
                "Address" | "AddressType" | "Name" | "Alias" | "Modalias",
            )
            | (Kind::Service | Kind::Characteristic | Kind::Descriptor, "UUID") => {
                let string = String::try_from(value)?;
                ensure!(
                    string.len() <= 256 && !string.chars().any(char::is_control),
                    "invalid Bluetooth string property"
                );
                Value::String(string)
            }
            (Kind::Adapter, "Powered" | "Discovering")
            | (
                Kind::Device,
                "Paired" | "Connected" | "ServicesResolved" | "LegacyPairing" | "Trusted"
                | "Blocked",
            )
            | (Kind::Service, "Primary")
            | (Kind::Characteristic, "Notifying") => Value::Boolean(bool::try_from(value)?),
            (Kind::Device, "RSSI" | "TxPower") => Value::I16(i16::try_from(value)?),
            (Kind::Device, "Appearance") | (Kind::Characteristic, "MTU") => {
                Value::U16(u16::try_from(value)?)
            }
            (Kind::Device, "Class") => Value::U32(u32::try_from(value)?),
            (Kind::Adapter | Kind::Device, "UUIDs")
            | (Kind::Characteristic | Kind::Descriptor, "Flags") => {
                let mut values = Vec::<String>::try_from(value)?;
                ensure!(
                    values.len() <= 64
                        && values
                            .iter()
                            .all(|value| value.len() <= 64 && !value.chars().any(char::is_control)),
                    "invalid Bluetooth string collection"
                );
                values.retain(|value| {
                    !matches!(value.as_str(), "write-acquired" | "notify-acquired")
                });
                Value::Strings(values)
            }
            (Kind::Device, "Adapter")
            | (Kind::Service, "Device")
            | (Kind::Characteristic, "Service")
            | (Kind::Descriptor, "Characteristic") => {
                Value::Path(OwnedObjectPath::try_from(value)?.to_string())
            }
            (Kind::Service, "Includes") => Value::Paths(
                Vec::<OwnedObjectPath>::try_from(value)?
                    .into_iter()
                    .map(|path| path.to_string())
                    .collect(),
            ),
            (Kind::Characteristic | Kind::Descriptor, "Value") => {
                let bytes = Vec::<u8>::try_from(value)?;
                ensure!(bytes.len() <= 65536, "GATT value exceeds limit");
                Value::Bytes(bytes)
            }
            (Kind::Device, "ManufacturerData") => {
                let values = HashMap::<u16, OwnedValue>::try_from(value)?;
                ensure!(values.len() <= 64, "Bluetooth advertisement exceeds limit");
                Value::Manufacturer(
                    values
                        .into_iter()
                        .map(|(key, value)| Ok((key, advertisement(value)?)))
                        .collect::<Result<_>>()?,
                )
            }
            (Kind::Device, "ServiceData") => {
                let values = HashMap::<String, OwnedValue>::try_from(value)?;
                ensure!(
                    values.len() <= 64 && values.keys().all(|key| key.len() <= 64),
                    "Bluetooth advertisement exceeds limit"
                );
                Value::Services(
                    values
                        .into_iter()
                        .map(|(key, value)| Ok((key, advertisement(value)?)))
                        .collect::<Result<_>>()?,
                )
            }
            _ => continue,
        };
        result.insert(name, value);
    }
    Ok(result)
}
fn advertisement(value: OwnedValue) -> Result<Vec<u8>> {
    let bytes = Vec::<u8>::try_from(value)?;
    ensure!(bytes.len() <= 512, "Bluetooth advertisement exceeds limit");
    Ok(bytes)
}

impl HostObject {
    pub(crate) fn path(&self, name: &str) -> Result<&str> {
        match self.properties.get(name) {
            Some(Value::Path(value)) => Ok(value),
            _ => anyhow::bail!("Bluetooth ancestry unavailable"),
        }
    }
    pub(crate) fn string(&self, name: &str) -> Result<&str> {
        match self.properties.get(name) {
            Some(Value::String(value)) => Ok(value),
            _ => anyhow::bail!("Bluetooth property unavailable"),
        }
    }
    pub(crate) fn boolean(&self, name: &str) -> bool {
        matches!(self.properties.get(name), Some(Value::Boolean(true)))
    }
}
