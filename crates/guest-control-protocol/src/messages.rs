use firemage_guest_protocol::TerminalConfig;
use firemage_mount_types::GuestAttachmentConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VERSION: u32 = 1;
pub const PORT: u32 = 1023;
pub const TERMINAL_PORT: u32 = 1022;
pub const MOUNT_PORT: u32 = 1021;
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const MAX_BINDINGS: usize = 64;
/// The only names `HardwareEnvironment` may set or unset in new guest sessions.
pub const HARDWARE_VARIABLES: [&str; 2] = ["USBMUXD_SOCKET_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub generation: u64,
    pub config: GuestAttachmentConfig,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub generation: u64,
    pub mounts: Vec<Binding>,
    pub terminal: Option<TerminalConfig>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub request_id: String,
    pub expected_generation: u64,
    pub generation: u64,
    pub command: Command,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Credentials {
        projections: crate::CredentialProjections,
    },
    Status,
    ShutdownCapabilities,
    Shutdown,
    MountCapabilities,
    MountStatus,
    AdoptRun {
        run_token: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    ReleaseBoot {
        run_token: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    SuspendRun {
        run_token: String,
        freeze_id: String,
    },
    ResumeRun {
        run_token: String,
        freeze_id: String,
    },
    AbortSuspension {
        run_token: String,
        freeze_id: String,
        bindings: Vec<crate::MountRunBinding>,
    },
    MountFailure {
        run_token: String,
        mount_id: String,
        binding_generation: u64,
        code: firemage_mount_types::MountErrorCode,
    },
    RenewMount {
        run_token: String,
        mount_id: String,
        expected_binding_generation: u64,
        binding_generation: u64,
    },
    ReplaceMounts {
        bindings: Vec<Binding>,
    },
    Terminal {
        config: Option<TerminalConfig>,
    },
    Freeze,
    Thaw,
    Ready,
    UsbCapabilities,
    UsbPrepare(crate::UsbPrepare),
    UsbDetach {
        attachment: uuid::Uuid,
        generation: u64,
    },
    UsbStatus,
    /// Hardware variables for sessions started later; `None` unsets a name.
    HardwareEnvironment {
        values: BTreeMap<String, Option<String>>,
    },
}

impl Command {
    pub fn is_mount_v2(&self) -> bool {
        matches!(
            self,
            Self::MountCapabilities
                | Self::MountStatus
                | Self::AdoptRun { .. }
                | Self::ReleaseBoot { .. }
                | Self::SuspendRun { .. }
                | Self::ResumeRun { .. }
                | Self::AbortSuspension { .. }
                | Self::MountFailure { .. }
        )
    }
    pub fn is_usb(&self) -> bool {
        matches!(
            self,
            Self::UsbCapabilities | Self::UsbPrepare(_) | Self::UsbDetach { .. } | Self::UsbStatus
        )
    }

    /// Applies at any control generation and never changes it.
    pub fn is_generation_neutral(&self) -> bool {
        matches!(
            self,
            Self::HardwareEnvironment { .. }
                | Self::Credentials { .. }
                | Self::ShutdownCapabilities
                | Self::Shutdown
        )
    }

    pub fn is_read_only(&self) -> bool {
        matches!(
            self,
            Self::Status
                | Self::ShutdownCapabilities
                | Self::MountCapabilities
                | Self::MountStatus
                | Self::UsbCapabilities
                | Self::UsbStatus
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub generation: u64,
    pub freezer: bool,
    pub terminal: bool,
    pub terminal_available: bool,
    pub mounts: Vec<Binding>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub version: u32,
    pub request_id: String,
    pub status: Status,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb: Option<crate::UsbStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_capabilities: Option<crate::MountCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_progress: Option<firemage_mount_types::VmMountStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown: Option<ShutdownCapabilities>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShutdownCapabilities {
    pub managed_supervisor: bool,
}
