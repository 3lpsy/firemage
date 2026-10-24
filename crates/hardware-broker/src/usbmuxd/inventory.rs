use anyhow::{Result, ensure};
use firemage_hardware_usbmuxd::plist::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbmuxdObservation {
    pub id: uuid::Uuid,
    pub epoch: uuid::Uuid,
    pub upstream_id: u32,
    pub udid: String,
    pub product_id: u16,
    /// Host-only Linux bus/address correlation; never forwarded as guest device authority.
    pub location_id: Option<u32>,
}
impl UsbmuxdObservation {
    pub fn attached(&self, synthetic_id: u32) -> Value {
        Value::dict([
            ("MessageType", Value::String("Attached".into())),
            ("DeviceID", Value::Integer(synthetic_id.into())),
            (
                "Properties",
                Value::dict([
                    ("DeviceID", Value::Integer(synthetic_id.into())),
                    ("SerialNumber", Value::String(self.udid.clone())),
                    ("ConnectionType", Value::String("USB".into())),
                    ("ProductID", Value::Integer(self.product_id.into())),
                ]),
            ),
        ])
    }
}

/// A watcher epoch never accepts a reused upstream ID or an ambiguous device identity.
#[derive(Default)]
pub struct UsbmuxdInventory {
    epoch: Option<uuid::Uuid>,
    seen: BTreeSet<u32>,
    devices: BTreeMap<u32, UsbmuxdObservation>,
    ambiguous: BTreeSet<String>,
}
impl UsbmuxdInventory {
    pub fn begin(&mut self) -> uuid::Uuid {
        self.devices.clear();
        self.ambiguous.clear();
        self.seen.clear();
        let epoch = uuid::Uuid::new_v4();
        self.epoch = Some(epoch);
        epoch
    }
    pub fn clear(&mut self) {
        self.epoch = None;
        self.devices.clear();
        self.ambiguous.clear();
    }
    pub fn epoch(&self) -> Option<uuid::Uuid> {
        self.epoch
    }
    pub fn devices(&self) -> Vec<UsbmuxdObservation> {
        self.devices
            .values()
            .filter(|device| !self.ambiguous.contains(&device.udid))
            .cloned()
            .collect()
    }
    pub fn ensure_current(&self, observation: &UsbmuxdObservation) -> Result<()> {
        ensure!(
            self.epoch == Some(observation.epoch)
                && self.devices.get(&observation.upstream_id) == Some(observation)
                && !self.ambiguous.contains(&observation.udid),
            "usbmuxd device observation expired"
        );
        Ok(())
    }
    pub fn apply(&mut self, value: &Value) -> Result<()> {
        let epoch = self
            .epoch
            .ok_or_else(|| anyhow::anyhow!("usbmuxd watcher unavailable"))?;
        let result = self.apply_inner(epoch, value);
        if result.is_err() {
            self.clear();
        }
        result
    }
    fn apply_inner(&mut self, epoch: uuid::Uuid, value: &Value) -> Result<()> {
        let id = u32::try_from(value.get("DeviceID")?.integer()?)?;
        match value.get("MessageType")?.string()? {
            "Attached" => {
                ensure!(
                    id > 0
                        && self.seen.len() < 65536
                        && !self.seen.contains(&id)
                        && self.devices.len() < firemage_hardware_types::MAX_OBSERVATIONS,
                    "usbmuxd watcher identity order or capacity exceeded"
                );
                let properties = value.get("Properties")?;
                if properties.get("ConnectionType")?.string()? == "Network" {
                    self.seen.insert(id);
                    return Ok(());
                }
                ensure!(
                    properties.get("ConnectionType")?.string()? == "USB"
                        && properties.get("DeviceID")?.integer()? == u64::from(id),
                    "invalid usbmuxd device identity"
                );
                let udid = properties.get("SerialNumber")?.string()?.to_owned();
                firemage_hardware_types::HardwareIdentity::Usbmuxd { udid: udid.clone() }
                    .ensure_valid()?;
                let product_id = u16::try_from(properties.get("ProductID")?.integer()?)?;
                let location_id = properties
                    .as_dict()?
                    .get("LocationID")
                    .map(|value| -> Result<u32> {
                        let location = u32::try_from(value.integer()?)?;
                        ensure!(
                            location >> 16 > 0 && (1..=127).contains(&(location & 0xffff)),
                            "invalid usbmuxd device location"
                        );
                        Ok(location)
                    })
                    .transpose()?;
                if self.devices.values().any(|device| device.udid == udid) {
                    self.ambiguous.insert(udid.clone());
                }
                self.devices.insert(
                    id,
                    UsbmuxdObservation {
                        id: uuid::Uuid::new_v4(),
                        epoch,
                        upstream_id: id,
                        udid,
                        product_id,
                        location_id,
                    },
                );
                self.seen.insert(id);
            }
            "Detached" => {
                self.devices.remove(&id);
            }
            _ => anyhow::bail!("unsupported usbmuxd watcher event"),
        }
        Ok(())
    }
}
