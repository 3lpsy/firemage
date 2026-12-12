//! Desktop navigation paths and guards shared by the app shell and resource views.

mod credentials;
mod leave;
mod navigation;
mod page;
mod query;
mod vm;
mod vm_path;
mod vm_tabs;

#[cfg(test)]
mod tests;

pub use credentials::{CredentialsPath, CredentialsTab};
pub use leave::{
    NavigationGuard, blocked_restore_path, is_leave_allowed, leave, use_leave_guard,
    use_navigation_guard,
};
pub use navigation::{
    ensure_canonical_credentials, ensure_canonical_vm_tab, navigate, navigate_asset,
    navigate_credentials, navigate_hardware, navigate_mount_editor, navigate_path,
    navigate_secrets, navigate_service_editor, navigate_vm, navigate_vm_editor, navigate_vm_tab,
    use_asset_path, use_credentials_path, use_egress_path, use_hardware_path, use_mount_path,
    use_page, use_secrets_path, use_service_path, use_snapshot_id, use_vm_id,
};
pub use page::*;
pub use query::{normalize_path, replace_route_query, route_path, route_query, split_route_query};
pub use vm::VmTab;
pub use vm_path::{VmPath, parse_vm_path, vm_tab_path};
pub use vm_tabs::{AdvancedTab, BootTab, EgressTab, LogsTab, NetworkTab, OverviewTab, StorageTab};
