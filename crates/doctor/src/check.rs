use firemage_wire::{FindingSeverity, HostFinding};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(into = "&'static str")]
pub enum Group {
    Config,
    Host,
    Binaries,
    Jailer,
    Paths,
    Tools,
    Network,
    Vmm,
    Hardware,
    Services,
    Mounts,
    Listen,
}
impl From<Group> for &'static str {
    fn from(group: Group) -> Self {
        match group {
            Group::Config => "config",
            Group::Host => "host",
            Group::Binaries => "binaries",
            Group::Jailer => "jailer",
            Group::Paths => "paths",
            Group::Tools => "tools",
            Group::Network => "network",
            Group::Vmm => "vmm",
            Group::Hardware => "hardware",
            Group::Services => "services",
            Group::Mounts => "mounts",
            Group::Listen => "listen",
        }
    }
}

/// Every check id in report order with its group; docs/CLI.md lists the same table.
pub const CATALOG: &[(&str, Group)] = &[
    ("config", Group::Config),
    ("config-file", Group::Config),
    ("root", Group::Host),
    ("kvm", Group::Host),
    ("tun", Group::Host),
    ("cgroup2", Group::Host),
    ("cgroup-controllers", Group::Host),
    ("firemage-binary", Group::Binaries),
    ("firecracker", Group::Binaries),
    ("jailer", Group::Binaries),
    ("jailer-range", Group::Jailer),
    ("jailer-fsize", Group::Jailer),
    ("data-dir", Group::Paths),
    ("kernel-dir", Group::Paths),
    ("asset-dir", Group::Paths),
    ("snapshot-dir", Group::Paths),
    ("oci-cache", Group::Paths),
    ("sockets", Group::Paths),
    ("egress", Group::Paths),
    ("mkfs.ext4", Group::Tools),
    ("debugfs", Group::Tools),
    ("e2fsck", Group::Tools),
    ("resize2fs", Group::Tools),
    ("ip", Group::Tools),
    ("nft", Group::Tools),
    ("extraction", Group::Tools),
    ("worker-sandbox", Group::Tools),
    ("dbus-daemon", Group::Tools),
    ("credential-workers", Group::Tools),
    ("net-admin", Group::Network),
    ("network-routing-lock", Group::Network),
    ("net-raw", Group::Network),
    ("nflog", Group::Network),
    ("nft-log-group", Group::Network),
    ("trusted", Group::Vmm),
    ("local-roots", Group::Vmm),
    ("hardware-identity", Group::Hardware),
    ("raw-usb", Group::Hardware),
    ("usbmuxd", Group::Hardware),
    ("bluetooth", Group::Hardware),
    ("service-map-cgroup", Group::Services),
    ("mount-roots", Group::Mounts),
    ("listen", Group::Listen),
];

/// One check result; `fix` is fixed prose plus paths and ids, never configuration values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub group: Group,
    pub status: Status,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Check {
    pub fn new(id: &'static str, status: Status, message: impl Into<String>) -> Self {
        let group = CATALOG
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, group)| *group);
        debug_assert!(group.is_some(), "unknown check id {id}");
        Self {
            id,
            group: group.unwrap_or(Group::Host),
            status,
            message: message.into(),
            fix: None,
        }
    }
    pub fn ok(id: &'static str, message: impl Into<String>) -> Self {
        Self::new(id, Status::Ok, message)
    }
    pub fn warn(id: &'static str, message: impl Into<String>) -> Self {
        Self::new(id, Status::Warn, message)
    }
    pub fn fail(id: &'static str, message: impl Into<String>) -> Self {
        Self::new(id, Status::Fail, message)
    }
    pub fn skip(id: &'static str, message: impl Into<String>) -> Self {
        Self::new(id, Status::Skip, message)
    }
    /// Warn or fail by `severity`; the gate rules choose one per scope.
    pub fn finding(
        id: &'static str,
        severity: FindingSeverity,
        message: impl Into<String>,
    ) -> Self {
        match severity {
            FindingSeverity::Warn => Self::warn(id, message),
            FindingSeverity::Fail => Self::fail(id, message),
        }
    }
    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
    /// The wire form of a warning or failure; `None` for ok and skip rows.
    pub fn host_finding(&self) -> Option<HostFinding> {
        let severity = match self.status {
            Status::Warn => FindingSeverity::Warn,
            Status::Fail => FindingSeverity::Fail,
            Status::Ok | Status::Skip => return None,
        };
        Some(HostFinding {
            check: self.id.into(),
            severity,
            message: self.message.clone(),
        })
    }
    pub fn is_finding(&self) -> bool {
        matches!(self.status, Status::Warn | Status::Fail)
    }
}

/// Orders `checks` by the catalog, keeping the emitted order within one id.
pub(crate) fn sort(checks: &mut [Check]) {
    checks.sort_by_key(|check| CATALOG.iter().position(|(id, _)| *id == check.id));
}
