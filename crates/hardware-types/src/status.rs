use crate::{
    HardwareDevice, HardwareEndpoints, HardwareGrants, HardwareMethod, HardwareObservation,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareState {
    #[default]
    Disabled,
    Present,
    Unavailable,
    Busy,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareCapability {
    pub method: HardwareMethod,
    pub state: HardwareState,
    pub reason: Option<String>,
    /// Host socket identity; administrators only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HardwareHostEndpoint>,
}

/// Whether a host value came from configuration or was discovered at runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareValueSource {
    Configured,
    Discovered,
}

/// The socket a host backend uses and the identities it accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareHostEndpoint {
    pub socket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
    pub peer_uid_source: HardwareValueSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapters: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapters_source: Option<HardwareValueSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareInventory {
    pub capabilities: Vec<HardwareCapability>,
    pub devices: Vec<HardwareDevice>,
    pub observations: Vec<HardwareObservation>,
}

impl HardwareInventory {
    /// Narrows capabilities, enrolled devices and observations to one access method.
    pub fn for_method(&self, method: HardwareMethod) -> Self {
        Self {
            capabilities: self
                .capabilities
                .iter()
                .filter(|row| row.method == method)
                .cloned()
                .collect(),
            devices: self
                .devices
                .iter()
                .filter(|row| row.identity.method() == method)
                .cloned()
                .collect(),
            observations: self
                .observations
                .iter()
                .filter(|row| row.identity.method() == method)
                .cloned()
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDiscovery {
    pub id: uuid::Uuid,
    pub expires_at_ms: i64,
    pub observations: Vec<HardwareObservation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmHardware {
    pub vm_id: uuid::Uuid,
    pub revision: u64,
    pub desired: HardwareGrants,
    pub endpoints: HardwareEndpoints,
    pub devices: Vec<HardwareDevice>,
    pub active_connections: u32,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub pending: bool,
    pub error: Option<String>,
    #[serde(default)]
    pub raw_usb: Option<HardwareCapability>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareOperation {
    List,
    Listen,
    Connect,
    Disconnect,
    PairRecord,
    ReadBuid,
    Read,
    Write,
    Notify,
    Discover,
    Denied,
    Attach,
    Detach,
    Reconnect,
    Transfer,
    RecoveryFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardwareVerdict {
    Allowed,
    Denied,
    Unavailable,
    Revoked,
    Busy,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareEvent {
    pub id: uuid::Uuid,
    pub vm_id: uuid::Uuid,
    pub run_id: Option<uuid::Uuid>,
    pub device_id: Option<uuid::Uuid>,
    pub generation: u64,
    pub method: HardwareMethod,
    pub operation: HardwareOperation,
    pub port: Option<u16>,
    pub verdict: HardwareVerdict,
    pub started_at_ms: i64,
    pub duration_ms: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_usb: Option<RawUsbTransfers>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawUsbTransfers {
    pub submitted: u64,
    pub completed: u64,
    pub errors: u64,
    #[serde(default)]
    pub stream_errors: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareEventFilter {
    pub vm: Option<uuid::Uuid>,
    pub run: Option<uuid::Uuid>,
    pub device: Option<uuid::Uuid>,
    pub before: Option<i64>,
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareEventPage {
    pub events: Vec<HardwareEvent>,
    pub next_cursor: Option<i64>,
}
