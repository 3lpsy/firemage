//! Desktop navigation names shared by the app shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Vms,
    Snapshots,
    Networks,
    Egress,
    Hardware,
    Kernels,
    Assets,
    Mounts,
    Services,
    Activity,
    Tokens,
    Credentials,
    Users,
    Config,
    Host,
}
impl Page {
    /// Sidebar entries in deck order; Host sits in the sidebar footer.
    pub const SIDEBAR: [Self; 10] = [
        Self::Vms,
        Self::Snapshots,
        Self::Kernels,
        Self::Assets,
        Self::Credentials,
        Self::Mounts,
        Self::Services,
        Self::Networks,
        Self::Egress,
        Self::Hardware,
    ];
    /// Account and administration pages opened from the profile menu.
    pub const PROFILE: [Self; 4] = [Self::Users, Self::Tokens, Self::Activity, Self::Config];
    pub fn label(self) -> &'static str {
        match self {
            Self::Vms => "Virtual machines",
            Self::Snapshots => "Snapshots",
            Self::Networks => "Networks",
            Self::Egress => "Egress",
            Self::Hardware => "Hardware",
            Self::Kernels => "Kernels",
            Self::Assets => "Assets",
            Self::Mounts => "Mounts",
            Self::Services => "Services",
            Self::Activity => "Activity",
            Self::Tokens => "API tokens",
            Self::Credentials => "Credentials",
            Self::Users => "Users",
            Self::Config => "Configuration",
            Self::Host => "Host",
        }
    }
    pub fn is_admin(self) -> bool {
        matches!(self, Self::Users | Self::Config)
    }
    /// Members never see administrator-only pages in navigation or the shell.
    pub fn is_visible_to(self, admin: bool) -> bool {
        admin || !self.is_admin()
    }
    pub fn is_profile(self) -> bool {
        Self::PROFILE.contains(&self)
    }
}

mod credentials;
pub use credentials::{CredentialsPath, CredentialsTab};
mod leave;
mod navigation;
pub use leave::{NavigationGuard, is_leave_allowed, leave, use_leave_guard, use_navigation_guard};
pub use navigation::{
    ensure_canonical_credentials, ensure_canonical_vm_tab, navigate, navigate_asset,
    navigate_credentials, navigate_hardware, navigate_mount_editor, navigate_secrets,
    navigate_service_editor, navigate_vm, navigate_vm_editor, navigate_vm_tab, use_asset_path,
    use_credentials_path, use_egress_path, use_hardware_path, use_mount_path, use_page,
    use_secrets_path, use_service_path, use_snapshot_id, use_vm_id,
};

impl Page {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Vms => "vms",
            Self::Snapshots => "snapshots",
            Self::Networks => "networks",
            Self::Egress => "egress",
            Self::Hardware => "hardware",
            Self::Kernels => "kernels",
            Self::Assets => "assets",
            Self::Mounts => "mounts",
            Self::Services => "services",
            Self::Activity => "activity",
            Self::Tokens => "tokens",
            Self::Credentials => "credentials",
            Self::Users => "users",
            Self::Config => "config",
            Self::Host => "host",
        }
    }
    pub fn from_slug(slug: &str) -> Self {
        match slug
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or_default()
        {
            "snapshots" => Self::Snapshots,
            "networks" => Self::Networks,
            "egress" => Self::Egress,
            "hardware" => Self::Hardware,
            "kernels" => Self::Kernels,
            "assets" => Self::Assets,
            "mounts" => Self::Mounts,
            "services" => Self::Services,
            "activity" => Self::Activity,
            "tokens" => Self::Tokens,
            "secrets" | "credentials" => Self::Credentials,
            "users" => Self::Users,
            "config" => Self::Config,
            "host" => Self::Host,
            _ => Self::Vms,
        }
    }
}

#[cfg(test)]
#[path = "tests/page_tests.rs"]
mod tests;

mod vm;
mod vm_path;
pub use vm::VmTab;
mod vm_tabs;
pub use vm_path::{VmPath, parse_vm_path, vm_tab_path};
pub use vm_tabs::{AdvancedTab, BootTab, EgressTab, NetworkTab, OverviewTab, StorageTab};
