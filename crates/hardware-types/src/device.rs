use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareMethod {
    RawUsb,
    Usbmuxd,
    Bluetooth,
}

impl HardwareMethod {
    /// Every method, in inventory display order.
    pub const ALL: [Self; 3] = [Self::RawUsb, Self::Usbmuxd, Self::Bluetooth];

    /// Service methods reach the guest through a gateway port; raw USB attaches directly.
    pub fn is_network_service(self) -> bool {
        self != Self::RawUsb
    }

    pub fn network_services() -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(|method| method.is_network_service())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum HardwareIdentity {
    #[serde(alias = "ios")]
    Usbmuxd { udid: String },
    RawUsb {
        vendor: u16,
        product: u16,
        serial: Option<String>,
        descriptor_sha256: String,
        /// Temporary identities include the current observation; durable identities omit it.
        observation: Option<uuid::Uuid>,
    },
    Bluetooth {
        adapter: String,
        address: String,
        address_type: BluetoothAddressType,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BluetoothAddressType {
    Public,
    Random,
}

impl HardwareIdentity {
    pub fn method(&self) -> HardwareMethod {
        match self {
            Self::Usbmuxd { .. } => HardwareMethod::Usbmuxd,
            Self::RawUsb { .. } => HardwareMethod::RawUsb,
            Self::Bluetooth { .. } => HardwareMethod::Bluetooth,
        }
    }

    pub fn ensure_valid(&self) -> Result<()> {
        match self {
            Self::Usbmuxd { udid } => firemage_errors::ensure_valid!(
                (8..=128).contains(&udid.len())
                    && udid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
                "invalid usbmuxd device identifier"
            ),
            Self::RawUsb {
                serial,
                descriptor_sha256,
                observation,
                ..
            } => {
                firemage_errors::ensure_valid!(
                    descriptor_sha256.len() == 64
                        && descriptor_sha256
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                    "invalid USB descriptor fingerprint"
                );
                firemage_errors::ensure_valid!(
                    serial.as_ref().is_none_or(|serial| !serial.is_empty()
                        && serial.len() <= 255
                        && !serial.chars().any(char::is_control)),
                    "invalid USB serial number"
                );
                firemage_errors::ensure_valid!(
                    observation.is_none_or(|id| !id.is_nil())
                        && (observation.is_some() || serial.is_some()),
                    "raw USB requires a current observation or durable serial identity"
                );
            }
            Self::Bluetooth {
                adapter, address, ..
            } => {
                ensure_bluetooth_address(adapter)?;
                ensure_bluetooth_address(address)?;
            }
        }
        Ok(())
    }
}

pub fn ensure_bluetooth_address(value: &str) -> Result<()> {
    firemage_errors::ensure_valid!(
        value.len() == 17
            && value.bytes().enumerate().all(|(i, b)| {
                if i % 3 == 2 {
                    b == b':'
                } else {
                    b.is_ascii_digit() || (b'A'..=b'F').contains(&b)
                }
            })
            && value != "00:00:00:00:00:00",
        "Bluetooth addresses must use uppercase colon-separated hexadecimal"
    );
    Ok(())
}

pub fn ensure_hardware_alias(alias: &str) -> Result<()> {
    firemage_errors::ensure_valid!(
        !alias.is_empty()
            && alias.len() <= 64
            && alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "hardware alias must contain 1-64 letters, digits, dots, underscores or hyphens"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareLifetime {
    Durable,
    Temporary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareObservation {
    pub id: uuid::Uuid,
    pub revision: u64,
    pub identity: HardwareIdentity,
    pub name: String,
    pub lifetime: HardwareLifetime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDevice {
    pub id: uuid::Uuid,
    pub revision: u64,
    pub alias: String,
    pub identity: HardwareIdentity,
    pub lifetime: HardwareLifetime,
    pub state: crate::HardwareState,
    pub attachments: Vec<HardwareVmReference>,
    pub active_connections: u32,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareVmReference {
    pub vm_id: uuid::Uuid,
    pub vm_name: String,
    pub access: crate::HardwareAccess,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareEnroll {
    pub observation: uuid::Uuid,
    pub revision: u64,
    pub alias: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareRename {
    pub revision: u64,
    pub alias: String,
}
