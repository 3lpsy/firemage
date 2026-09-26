/// Sub tabs grouped under Overview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverviewTab {
    #[default]
    Resources,
    Isolation,
    Configuration,
}
/// Sub tabs grouped under Network; each selects the event kinds its table lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkTab {
    #[default]
    Flows,
    Proxy,
    Tunnels,
    Dns,
}
/// Sub tabs grouped under Advanced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdvancedTab {
    #[default]
    Metadata,
    FirecrackerLogs,
    FirecrackerApi,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmTab {
    Overview(OverviewTab),
    Egress,
    Environment,
    Attachments,
    Boot,
    Serial,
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
    pub const ALL: [Self; 12] = [
        Self::Overview(OverviewTab::Resources),
        Self::Egress,
        Self::Environment,
        Self::Attachments,
        Self::Boot,
        Self::Serial,
        Self::Network(NetworkTab::Flows),
        Self::WebShell,
        Self::Files,
        Self::Snapshots,
        Self::History,
        Self::Advanced(AdvancedTab::Metadata),
    ];
    const OVERVIEW: [Self; 3] = [
        Self::Overview(OverviewTab::Resources),
        Self::Overview(OverviewTab::Isolation),
        Self::Overview(OverviewTab::Configuration),
    ];
    const NETWORK: [Self; 4] = [
        Self::Network(NetworkTab::Flows),
        Self::Network(NetworkTab::Proxy),
        Self::Network(NetworkTab::Tunnels),
        Self::Network(NetworkTab::Dns),
    ];
    const ADVANCED: [Self; 3] = [
        Self::Advanced(AdvancedTab::Metadata),
        Self::Advanced(AdvancedTab::FirecrackerLogs),
        Self::Advanced(AdvancedTab::FirecrackerApi),
    ];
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
            Self::Network(_) => Self::Network(NetworkTab::default()),
            Self::Advanced(_) => Self::Advanced(AdvancedTab::default()),
            other => other,
        }
    }
    pub fn sub_tabs(self) -> &'static [Self] {
        match self {
            Self::Overview(_) => &Self::OVERVIEW,
            Self::Network(_) => &Self::NETWORK,
            Self::Advanced(_) => &Self::ADVANCED,
            _ => &[],
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview(OverviewTab::Resources) => "Resources",
            Self::Overview(OverviewTab::Isolation) => "Isolation",
            Self::Overview(OverviewTab::Configuration) => "Configuration",
            Self::Egress => "Egress",
            Self::Environment => "Environment",
            Self::Attachments => "Attachments",
            Self::Boot => "Boot",
            Self::Serial => "Serial",
            Self::Network(NetworkTab::Flows) => "Flows",
            Self::Network(NetworkTab::Proxy) => "Proxy",
            Self::Network(NetworkTab::Tunnels) => "Tunnels",
            Self::Network(NetworkTab::Dns) => "DNS",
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
            Self::Network(_) => "Network",
            Self::Advanced(_) => "Advanced",
            other => other.label(),
        }
    }
    fn group_slug(self) -> &'static str {
        match self {
            Self::Overview(_) => "overview",
            Self::Egress => "egress",
            Self::Environment => "environment",
            Self::Attachments => "attachments",
            Self::Boot => "boot",
            Self::Serial => "serial",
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
            Self::Network(NetworkTab::Flows) => return None,
            Self::Network(NetworkTab::Proxy) => "proxy",
            Self::Network(NetworkTab::Tunnels) => "tunnels",
            Self::Network(NetworkTab::Dns) => "dns",
            Self::Advanced(AdvancedTab::Metadata) => "metadata",
            Self::Advanced(AdvancedTab::FirecrackerLogs) => "firecracker-logs",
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
            "metadata" => Some(Self::Advanced(AdvancedTab::Metadata)),
            "firecracker-logs" => Some(Self::Advanced(AdvancedTab::FirecrackerLogs)),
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
#[derive(Debug, PartialEq, Eq)]
pub enum VmPath {
    Inventory,
    Create,
    Edit(String),
    /// `run` scopes the tabs to one Job run: `#vms/{id}/runs/{run}/{group}[/{sub}]`.
    Detail {
        id: String,
        tab: VmTab,
        run: Option<String>,
    },
}
pub fn parse_vm_path(path: &str) -> VmPath {
    if path.is_empty() {
        return VmPath::Inventory;
    }
    if path == "new" {
        return VmPath::Create;
    }
    let (id, suffix) = path.split_once('/').unwrap_or((path, ""));
    if id.is_empty() {
        return VmPath::Inventory;
    }
    if suffix == "edit" {
        return VmPath::Edit(id.into());
    }
    let (run, suffix) = match suffix.strip_prefix("runs/") {
        Some(rest) => {
            let (run, tab) = rest.split_once('/').unwrap_or((rest, ""));
            if run.is_empty() {
                return VmPath::Inventory;
            }
            (Some(run.to_owned()), tab)
        }
        None => (None, suffix),
    };
    if suffix.matches('/').count() > 1 {
        return VmPath::Inventory;
    }
    VmPath::Detail {
        id: id.into(),
        tab: VmTab::from_slug(suffix),
        run,
    }
}
/// Fragment path (without `#`) of a VM tab, optionally scoped to one run.
pub fn vm_tab_path(id: &str, tab: VmTab, run: Option<&str>) -> String {
    match run {
        Some(run) => format!("vms/{id}/runs/{run}/{}", tab.slug()),
        None => format!("vms/{id}/{}", tab.slug()),
    }
}

#[cfg(test)]
#[path = "vm_tests.rs"]
mod tests;
