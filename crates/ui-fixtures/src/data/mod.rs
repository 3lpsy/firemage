mod assets;
mod catalog;
mod credentials;
mod egress;
mod hardware;
mod host;
mod mounts_services;
mod network_events;
mod session;
mod shell;
mod vm_details;
mod vms;

pub use assets::{
    demo_asset_limits, demo_asset_source, demo_asset_text, demo_assets, demo_kernels,
};
pub use catalog::{
    demo_activity, demo_created_token, demo_credential_providers, demo_network_traffic,
    demo_networks, demo_secrets, demo_snapshot_limits, demo_snapshots, demo_tokens, demo_users,
};
pub use credentials::{
    demo_identities, demo_identity_events, demo_identity_usage, demo_server_trusts,
    demo_vm_identity_bindings,
};
pub use egress::{demo_egress_policies, demo_egress_proxies, demo_unix_grants};
pub use hardware::{
    demo_hardware_events, demo_hardware_inventory, demo_vm_hardware, empty_hardware_inventory,
};
pub use host::{
    available_host_updates, demo_config, demo_config_validation, demo_host, demo_host_updates,
    demo_image_cache, empty_host, readonly_config,
};
pub use mounts_services::{
    demo_mounts, demo_service_events, demo_service_maps, demo_vm_mount_diagnostics,
    demo_vm_mount_status,
};
pub use network_events::{demo_vm_network_events, demo_vm_network_summary};
pub use session::{
    CLOCK_EPOCH_MS, DEMO_ASSET_ID, DEMO_ASSET_REMOTE_ID, DEMO_IDENTITY_ID, DEMO_IDENTITY_MANUAL_ID,
    DEMO_JOB_ID, DEMO_MOUNT_ID, DEMO_NETWORK_ID, DEMO_POLICY_ID, DEMO_POLICY_SECONDARY_ID,
    DEMO_PROXY_ID, DEMO_PROXY_SECONDARY_ID, DEMO_RUN_LATEST_ID, DEMO_RUN_OLDER_ID, DEMO_SERVICE_ID,
    DEMO_TRUST_ID, DEMO_TRUST_UNUSED_ID, DEMO_VM_ID, expired_signed_out_session, member_session,
    signed_in_session, signed_out_session,
};
pub use shell::{
    demo_job_runs, demo_shell_added_sessions, demo_shell_sessions, demo_terminal_status,
};
pub use vm_details::{
    demo_firecracker_log, demo_guest_directory, demo_serial_log, demo_vm_attachments,
    demo_vm_config_export, demo_vm_egress, demo_vm_launch_plan, demo_vm_log_summary, demo_vm_logs,
    demo_vm_update_status, demo_vm_volumes,
};
pub use vms::{
    demo_vm_page, demo_vms, stopped_job_vm, stopped_persistent_vm, vm_page_from, web_shell_vm,
};
