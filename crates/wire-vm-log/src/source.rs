use serde::{Deserialize, Serialize};

/// The subsystem a VM log record comes from. Events name it with the `log_source` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmLogSource {
    /// Define, state changes, stop and delete.
    Lifecycle,
    /// Preparing, launching and booting the guest.
    Boot,
    /// API requests against the VM.
    Api,
    /// Spec and configuration updates.
    Config,
    /// Root disk, volumes and output disks.
    Disk,
    Mount,
    Network,
    Egress,
    /// The in-guest agent and guest control channel.
    Agent,
    /// Service maps and auxiliary services.
    Service,
    Hardware,
    /// Snapshots, pause and resume.
    Snapshot,
    Credentials,
    /// Terminal and web shell sessions.
    Shell,
}

impl VmLogSource {
    pub const ALL: [Self; 14] = [
        Self::Lifecycle,
        Self::Boot,
        Self::Api,
        Self::Config,
        Self::Disk,
        Self::Mount,
        Self::Network,
        Self::Egress,
        Self::Agent,
        Self::Service,
        Self::Hardware,
        Self::Snapshot,
        Self::Credentials,
        Self::Shell,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lifecycle => "lifecycle",
            Self::Boot => "boot",
            Self::Api => "api",
            Self::Config => "config",
            Self::Disk => "disk",
            Self::Mount => "mount",
            Self::Network => "network",
            Self::Egress => "egress",
            Self::Agent => "agent",
            Self::Service => "service",
            Self::Hardware => "hardware",
            Self::Snapshot => "snapshot",
            Self::Credentials => "credentials",
            Self::Shell => "shell",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.as_str() == text)
    }
}
