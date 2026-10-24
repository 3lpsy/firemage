use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum BluetoothValue {
    Boolean(bool),
    U16(u16),
    I16(i16),
    U32(u32),
    String(String),
    Strings(Vec<String>),
    Bytes(Vec<u8>),
    Path(String),
    Paths(Vec<String>),
    Manufacturer(BTreeMap<u16, Vec<u8>>),
    Services(BTreeMap<String, Vec<u8>>),
}
impl BluetoothValue {
    pub fn owned(&self) -> anyhow::Result<OwnedValue> {
        Ok(match self {
            Self::Boolean(value) => (*value).into(),
            Self::U16(value) => (*value).into(),
            Self::I16(value) => (*value).into(),
            Self::U32(value) => (*value).into(),
            Self::String(value) => Value::from(value.as_str()).try_to_owned()?,
            Self::Strings(value) => Value::from(value.clone()).try_to_owned()?,
            Self::Bytes(value) => Value::from(value.clone()).try_to_owned()?,
            Self::Path(value) => {
                Value::from(OwnedObjectPath::try_from(value.clone())?).try_to_owned()?
            }
            Self::Paths(value) => Value::from(
                value
                    .iter()
                    .map(|v| OwnedObjectPath::try_from(v.clone()))
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            )
            .try_to_owned()?,
            Self::Manufacturer(values) => Value::from(
                values
                    .iter()
                    .map(|(key, value)| Ok((*key, Value::from(value.clone()).try_to_owned()?)))
                    .collect::<anyhow::Result<std::collections::HashMap<_, OwnedValue>>>()?,
            )
            .try_to_owned()?,
            Self::Services(values) => Value::from(
                values
                    .iter()
                    .map(|(key, value)| {
                        Ok((key.clone(), Value::from(value.clone()).try_to_owned()?))
                    })
                    .collect::<anyhow::Result<std::collections::HashMap<_, OwnedValue>>>()?,
            )
            .try_to_owned()?,
        })
    }
    pub fn signature(&self) -> &'static str {
        match self {
            Self::Boolean(_) => "b",
            Self::U16(_) => "q",
            Self::I16(_) => "n",
            Self::U32(_) => "u",
            Self::String(_) => "s",
            Self::Strings(_) => "as",
            Self::Bytes(_) => "ay",
            Self::Path(_) => "o",
            Self::Paths(_) => "ao",
            Self::Manufacturer(_) => "a{qv}",
            Self::Services(_) => "a{sv}",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BluetoothObjectKind {
    Adapter,
    Device,
    Service,
    Characteristic,
    Descriptor,
}
impl BluetoothObjectKind {
    pub fn interface(self) -> &'static str {
        match self {
            Self::Adapter => "org.bluez.Adapter1",
            Self::Device => "org.bluez.Device1",
            Self::Service => "org.bluez.GattService1",
            Self::Characteristic => "org.bluez.GattCharacteristic1",
            Self::Descriptor => "org.bluez.GattDescriptor1",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BluetoothObject {
    pub id: String,
    pub path: String,
    pub kind: BluetoothObjectKind,
    pub properties: BTreeMap<String, BluetoothValue>,
}
impl BluetoothObject {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.id.len() == 32 && self.id.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "invalid Bluetooth object handle"
        );
        anyhow::ensure!(
            self.path.starts_with("/org/bluez/") && self.path.len() <= 256,
            "invalid Bluetooth object path"
        );
        OwnedObjectPath::try_from(self.path.as_str())?;
        anyhow::ensure!(
            self.properties.len() <= 32
                && self.properties.keys().all(|key| key.len() <= 64
                    && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
                    && !matches!(key.as_str(), "WriteAcquired" | "NotifyAcquired")),
            "invalid Bluetooth properties"
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum BluetoothReply {
    Objects(Vec<BluetoothObject>),
    Empty,
    Bytes(Vec<u8>),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum BluetoothEvent {
    Added(BluetoothObject),
    Removed {
        path: String,
        kind: BluetoothObjectKind,
    },
    Properties {
        path: String,
        kind: BluetoothObjectKind,
        values: BTreeMap<String, BluetoothValue>,
        invalidated: Vec<String>,
    },
}

pub type BluetoothFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = anyhow::Result<BluetoothReply>> + Send + 'a>,
>;
pub trait BluetoothBroker: Send + Sync {
    fn request(&self, operation: crate::BluetoothRequest) -> BluetoothFuture<'_>;
    fn denied(&self) {}
}
