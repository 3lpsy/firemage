use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum BluetoothFailure {
    Busy,
    Denied,
    Unavailable,
    Failed,
}
impl BluetoothFailure {
    pub fn from_error(error: &anyhow::Error) -> Self {
        error
            .downcast_ref::<Self>()
            .copied()
            .unwrap_or(Self::Failed)
    }
    pub fn dbus_name(self) -> &'static str {
        match self {
            Self::Busy => "org.bluez.Error.InProgress",
            Self::Denied => "org.bluez.Error.NotAuthorized",
            Self::Unavailable => "org.bluez.Error.NotReady",
            Self::Failed => "org.bluez.Error.NotSupported",
        }
    }
}
impl std::fmt::Display for BluetoothFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Busy => "Bluetooth device is controlled by another client",
            Self::Denied => "Bluetooth operation denied",
            Self::Unavailable => "Bluetooth device requires a current connection",
            Self::Failed => "Bluetooth operation unavailable",
        })
    }
}
impl std::error::Error for BluetoothFailure {}
