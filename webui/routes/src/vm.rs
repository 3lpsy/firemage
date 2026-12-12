use crate::{AdvancedTab, BootTab, EgressTab, LogsTab, NetworkTab, OverviewTab, StorageTab};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmTab {
    Overview(OverviewTab),
    Egress(EgressTab),
    Environment,
    Credentials,
    Storage(StorageTab),
    Services,
    Hardware,
    Boot(BootTab),
    Logs(LogsTab),
    Network(NetworkTab),
    WebShell,
    Files,
    Snapshots,
    History,
    Advanced(AdvancedTab),
}
impl Default for VmTab {
    fn default() -> Self {
        Self::Overview(OverviewTab::default())
    }
}
impl VmTab {
    /// Top-level tab row; grouped entries carry their default sub tab.
    pub const ALL: [Self; 15] = [
        Self::Overview(OverviewTab::Resources),
        Self::Logs(LogsTab::VmLogs),
        Self::Storage(StorageTab::Attachments),
        Self::Environment,
        Self::Credentials,
        Self::Egress(EgressTab::Policy),
        Self::Network(NetworkTab::Flows),
        Self::Services,
        Self::WebShell,
        Self::Hardware,
        Self::Files,
        Self::Boot(BootTab::Userdata),
        Self::Snapshots,
        Self::History,
        Self::Advanced(AdvancedTab::Metadata),
    ];
    const OVERVIEW: [Self; 3] = [
        Self::Overview(OverviewTab::Resources),
        Self::Overview(OverviewTab::Isolation),
        Self::Overview(OverviewTab::Configuration),
    ];
    const STORAGE: [Self; 4] = [
        Self::Storage(StorageTab::Attachments),
        Self::Storage(StorageTab::Mounts),
        Self::Storage(StorageTab::Volumes),
        Self::Storage(StorageTab::RootDisk),
    ];
    const NETWORK: [Self; 5] = [
        Self::Network(NetworkTab::Flows),
        Self::Network(NetworkTab::Proxy),
        Self::Network(NetworkTab::Tunnels),
        Self::Network(NetworkTab::Dns),
        Self::Network(NetworkTab::Service),
    ];
    const EGRESS: [Self; 5] = [
        Self::Egress(EgressTab::Policy),
        Self::Egress(EgressTab::Proxy),
        Self::Egress(EgressTab::Rules),
        Self::Egress(EgressTab::Socks),
        Self::Egress(EgressTab::Tunnels),
    ];
    const BOOT: [Self; 5] = [
        Self::Boot(BootTab::Userdata),
        Self::Boot(BootTab::Configuration),
        Self::Boot(BootTab::SeedDisk),
        Self::Boot(BootTab::Files),
        Self::Boot(BootTab::MemoryManagement),
    ];
    const ADVANCED: [Self; 3] = [
        Self::Advanced(AdvancedTab::Metadata),
        Self::Advanced(AdvancedTab::FirecrackerLogs),
        Self::Advanced(AdvancedTab::FirecrackerApi),
    ];
    const LOGS: [Self; 2] = [Self::Logs(LogsTab::VmLogs), Self::Logs(LogsTab::Serial)];
    /// Snapshots belong to Persistent VMs and History to Jobs; every other tab is shared.
    pub fn is_shown_for(self, is_job: bool) -> bool {
        match self {
            Self::Snapshots => !is_job,
            Self::History => is_job,
            _ => true,
        }
    }
    /// The top-level entry that owns this tab.
    pub fn group(self) -> Self {
        match self {
            Self::Overview(_) => Self::Overview(OverviewTab::default()),
            Self::Storage(_) => Self::Storage(StorageTab::default()),
            Self::Network(_) => Self::Network(NetworkTab::default()),
            Self::Egress(_) => Self::Egress(EgressTab::default()),
            Self::Boot(_) => Self::Boot(BootTab::default()),
            Self::Advanced(_) => Self::Advanced(AdvancedTab::default()),
            Self::Logs(_) => Self::Logs(LogsTab::default()),
            other => other,
        }
    }
    pub fn sub_tabs(self) -> &'static [Self] {
        match self {
            Self::Overview(_) => &Self::OVERVIEW,
            Self::Storage(_) => &Self::STORAGE,
            Self::Network(_) => &Self::NETWORK,
            Self::Egress(_) => &Self::EGRESS,
            Self::Boot(_) => &Self::BOOT,
            Self::Advanced(_) => &Self::ADVANCED,
            Self::Logs(_) => &Self::LOGS,
            _ => &[],
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview(OverviewTab::Resources) => "Resources",
            Self::Overview(OverviewTab::Isolation) => "Isolation",
            Self::Overview(OverviewTab::Configuration) => "Configuration",
            Self::Egress(EgressTab::Policy) => "Policy",
            Self::Egress(EgressTab::Proxy) => "Proxy",
            Self::Egress(EgressTab::Rules) => "Rules",
            Self::Egress(EgressTab::Socks) => "SOCKS5",
            Self::Egress(EgressTab::Tunnels) => "Tunnels",
            Self::Environment => "Environment",
            Self::Credentials => "Credentials",
            Self::Storage(StorageTab::Attachments) => "Attachments",
            Self::Storage(StorageTab::Mounts) => "Mounts",
            Self::Storage(StorageTab::Volumes) => "Volumes",
            Self::Storage(StorageTab::RootDisk) => "Root Disk",
            Self::Services => "Services",
            Self::Hardware => "Hardware",
            Self::Boot(BootTab::Userdata) => "Userdata",
            Self::Boot(BootTab::Configuration) => "Resolved configuration",
            Self::Boot(BootTab::SeedDisk) => "Seed Disk",
            Self::Boot(BootTab::Files) => "Boot files",
            Self::Boot(BootTab::MemoryManagement) => "Memory Management",
            Self::Logs(LogsTab::VmLogs) => "VM Logs",
            Self::Logs(LogsTab::Serial) => "Serial Output",
            Self::Network(NetworkTab::Flows) => "Flows",
            Self::Network(NetworkTab::Proxy) => "Proxy",
            Self::Network(NetworkTab::Tunnels) => "Tunnels",
            Self::Network(NetworkTab::Dns) => "DNS",
            Self::Network(NetworkTab::Service) => "Service",
            Self::WebShell => "Web Shell",
            Self::Files => "Files",
            Self::Snapshots => "Snapshots",
            Self::History => "History",
            Self::Advanced(AdvancedTab::Metadata) => "Metadata",
            Self::Advanced(AdvancedTab::FirecrackerLogs) => "Firecracker Logs",
            Self::Advanced(AdvancedTab::FirecrackerApi) => "Firecracker API",
        }
    }
    /// Label for the top-level tab row.
    pub fn group_label(self) -> &'static str {
        match self {
            Self::Overview(_) => "Overview",
            Self::Storage(_) => "Storage",
            Self::Network(_) => "Network",
            Self::Egress(_) => "Egress",
            Self::Boot(_) => "Boot",
            Self::Advanced(_) => "Advanced",
            Self::Logs(_) => "Logs",
            other => other.label(),
        }
    }
    fn group_slug(self) -> &'static str {
        match self {
            Self::Overview(_) => "overview",
            Self::Egress(_) => "egress",
            Self::Environment => "environment",
            Self::Credentials => "credentials",
            Self::Storage(_) => "storage",
            Self::Services => "services",
            Self::Hardware => "hardware",
            Self::Boot(_) => "boot",
            Self::Logs(_) => "logs",
            Self::Network(_) => "network",
            Self::WebShell => "web-shell",
            Self::Files => "files",
            Self::Snapshots => "snapshots",
            Self::History => "history",
            Self::Advanced(_) => "advanced",
        }
    }
    fn sub_slug(self) -> Option<&'static str> {
        Some(match self {
            Self::Overview(OverviewTab::Resources) => return None,
            Self::Overview(OverviewTab::Isolation) => "isolation",
            Self::Overview(OverviewTab::Configuration) => "configuration",
            Self::Storage(StorageTab::Attachments) => "attachments",
            Self::Storage(StorageTab::Mounts) => "mounts",
            Self::Storage(StorageTab::Volumes) => "volumes",
            Self::Storage(StorageTab::RootDisk) => "root-disk",
            Self::Network(NetworkTab::Flows) => return None,
            Self::Network(NetworkTab::Proxy) => "proxy",
            Self::Network(NetworkTab::Tunnels) => "tunnels",
            Self::Network(NetworkTab::Dns) => "dns",
            Self::Network(NetworkTab::Service) => "service",
            Self::Egress(EgressTab::Policy) => "policy",
            Self::Egress(EgressTab::Proxy) => "proxy",
            Self::Egress(EgressTab::Rules) => "rules",
            Self::Egress(EgressTab::Socks) => "socks",
            Self::Egress(EgressTab::Tunnels) => "tunnels",
            Self::Boot(BootTab::Userdata) => "userdata",
            Self::Boot(BootTab::Configuration) => "configuration",
            Self::Boot(BootTab::SeedDisk) => "seed-disk",
            Self::Boot(BootTab::Files) => "files",
            Self::Boot(BootTab::MemoryManagement) => "memory-management",
            Self::Advanced(AdvancedTab::Metadata) => "metadata",
            Self::Advanced(AdvancedTab::FirecrackerLogs) => "firecracker-logs",
            Self::Logs(LogsTab::Serial) => "serial",
            Self::Advanced(AdvancedTab::FirecrackerApi) => "firecracker-api",
            _ => return None,
        })
    }
    /// Canonical fragment slug: `overview`, `overview/isolation`, `network/proxy`, ...
    pub fn slug(self) -> String {
        match self.sub_slug() {
            Some(sub) => format!("{}/{sub}", self.group_slug()),
            None => self.group_slug().to_owned(),
        }
    }
    /// Accepts canonical slugs, bare group slugs, and pre-grouping top-level slugs.
    pub fn from_slug(slug: &str) -> Self {
        let (group, sub) = slug.split_once('/').unwrap_or((slug, ""));
        let legacy = match group {
            "configuration" => Some(Self::Overview(OverviewTab::Configuration)),
            "isolation" | "security" => Some(Self::Overview(OverviewTab::Isolation)),
            "attachments" => Some(Self::Storage(StorageTab::Attachments)),
            "metadata" => Some(Self::Advanced(AdvancedTab::Metadata)),
            "firecracker-logs" => Some(Self::Advanced(AdvancedTab::FirecrackerLogs)),
            "serial" => Some(Self::Logs(LogsTab::Serial)),
            "userdata" => Some(Self::Boot(BootTab::Userdata)),
            _ => None,
        };
        if let Some(tab) = legacy.filter(|_| sub.is_empty()) {
            return tab;
        }
        let parent = Self::ALL
            .into_iter()
            .find(|tab| tab.group_slug() == group)
            .unwrap_or_default();
        parent
            .sub_tabs()
            .iter()
            .copied()
            .find(|tab| tab.sub_slug().is_some_and(|value| value == sub) || sub == "resources")
            .unwrap_or(parent)
    }
}

#[cfg(test)]
mod tests;
