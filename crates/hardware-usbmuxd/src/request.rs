use crate::plist::Value;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum UsbmuxdRequest {
    ListDevices,
    Listen,
    Connect { device: u32, port: u16 },
    ReadPairRecord { udid: String },
    ReadBuid,
}
impl UsbmuxdRequest {
    pub fn parse(value: &Value) -> Result<Self> {
        let fields = value.as_dict()?;
        ensure!(fields.len() <= 12, "too many usbmuxd request fields");
        let message = value.get("MessageType")?.string()?;
        for (key, value) in fields {
            match key.as_str() {
                "MessageType" | "DeviceID" | "PortNumber" | "PairRecordID" => {}
                "ClientVersionString" | "ProgName" | "BundleID" => {
                    ensure!(
                        value.string()?.len() <= 256,
                        "invalid usbmuxd client metadata"
                    );
                }
                "kLibUSBMuxVersion" => {
                    value.integer()?;
                }
                _ => bail!("unsupported usbmuxd field"),
            }
        }
        let request = match message {
            "ListDevices" => Self::ListDevices,
            "Listen" => Self::Listen,
            "ReadBUID" => Self::ReadBuid,
            "ReadPairRecord" => {
                let udid = value.get("PairRecordID")?.string()?.to_owned();
                firemage_hardware_types::HardwareIdentity::Usbmuxd { udid: udid.clone() }
                    .ensure_valid()?;
                Self::ReadPairRecord { udid }
            }
            "Connect" => {
                let device = u32::try_from(value.get("DeviceID")?.integer()?)?;
                let port = u16::try_from(value.get("PortNumber")?.integer()?)?.to_be();
                ensure!(device > 0 && port > 0, "invalid usbmuxd target");
                Self::Connect { device, port }
            }
            _ => bail!("usbmuxd operation denied"),
        };
        for key in ["DeviceID", "PortNumber", "PairRecordID"] {
            let allowed = match &request {
                Self::Connect { .. } => key == "DeviceID" || key == "PortNumber",
                Self::ReadPairRecord { .. } => key == "PairRecordID",
                _ => false,
            };
            ensure!(
                allowed || !fields.contains_key(key),
                "unexpected usbmuxd request field"
            );
        }
        Ok(request)
    }
    pub fn value(&self) -> Value {
        let message = match self {
            Self::ListDevices => "ListDevices",
            Self::Listen => "Listen",
            Self::Connect { .. } => "Connect",
            Self::ReadPairRecord { .. } => "ReadPairRecord",
            Self::ReadBuid => "ReadBUID",
        };
        let mut values = std::collections::BTreeMap::from([
            ("MessageType".into(), Value::String(message.into())),
            ("ProgName".into(), Value::String("firemage".into())),
        ]);
        match self {
            Self::Connect { device, port } => {
                values.insert("DeviceID".into(), Value::Integer((*device).into()));
                values.insert("PortNumber".into(), Value::Integer(port.to_be().into()));
            }
            Self::ReadPairRecord { udid } => {
                values.insert("PairRecordID".into(), Value::String(udid.clone()));
            }
            _ => {}
        }
        Value::Dict(values)
    }
}
