use anyhow::{Result, ensure};
use firemage_guest_control_protocol::UsbSpeed;
use serde::{Deserialize, Serialize};

/// The boot and kernel observation identify one connection, even when a bus address is reused.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceKey {
    pub boot: uuid::Uuid,
    pub bus_id: String,
    pub bus: u16,
    pub device: u16,
    pub inode: u64,
    pub filesystem: u64,
    pub descriptor_sha256: String,
    pub serial: Option<String>,
}

impl DeviceKey {
    pub fn ensure_valid(&self) -> Result<()> {
        ensure!(
            !self.boot.is_nil()
                && is_bus_id(&self.bus_id)
                && self.bus > 0
                && self.device > 0
                && self.device < 128
                && self
                    .bus_id
                    .split_once('-')
                    .is_some_and(|(bus, _)| bus.parse::<u16>() == Ok(self.bus))
                && self.inode > 0
                && self.descriptor_sha256.len() == 64
                && self
                    .descriptor_sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit()),
            "invalid raw USB observation"
        );
        ensure!(
            self.serial.as_ref().is_none_or(|serial| !serial.is_empty()
                && serial.len() <= 255
                && !serial.chars().any(char::is_control)),
            "invalid USB observation serial"
        );
        Ok(())
    }

    pub fn devid(&self) -> u32 {
        u32::from(self.bus) << 16 | u32::from(self.device)
    }
}

#[derive(Clone, Debug)]
pub struct ObservedDevice {
    pub observation: uuid::Uuid,
    pub key: DeviceKey,
    pub vendor: u16,
    pub product: u16,
    pub serial: Option<String>,
    pub manufacturer: String,
    pub name: String,
    pub speed: UsbSpeed,
    pub physical_port: String,
    pub descriptors: Vec<u8>,
    pub is_durable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriverBinding {
    /// Device-level binding uses None; interface numbers are cached kernel identities.
    pub interface: Option<u8>,
    pub driver: Option<String>,
}

pub(crate) fn is_bus_id(value: &str) -> bool {
    if value.len() > 31 {
        return false;
    }
    let Some((bus, ports)) = value.split_once('-') else {
        return false;
    };
    let number = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && part.parse::<u16>().is_ok_and(|value| value > 0)
    };
    number(bus) && !ports.is_empty() && ports.split('.').all(number)
}
