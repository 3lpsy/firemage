pub mod credentials;
pub mod networks;
pub mod users;
pub mod vms;

pub mod activity;

pub mod secret_refresh_generations;
pub mod secrets;

pub mod kernel_aliases;

pub mod file_assets;

pub mod snapshots;

pub mod upstream_proxies;

pub mod egress_policies;

pub mod vm_egress_policies;

pub mod vm_runs;

pub mod network_events;

pub mod mounts;

pub mod mount_attachments;

pub mod mount_grants;

pub mod credential_providers;

pub mod egress_policy_proxies;

pub mod service_maps;

pub mod service_events;

pub mod network_capture_totals;

pub mod hardware_devices;
pub mod hardware_events;
pub mod hardware_usb_leases;
pub mod vm_hardware;

#[cfg(test)]
mod tests;

pub mod managed_binding_sets;
pub mod managed_identities;
pub mod managed_identity_bindings;
pub mod managed_identity_events;
pub mod managed_identity_revisions;
pub mod managed_private_material;
pub mod managed_public_references;
pub mod managed_server_trust;

pub mod resource_sources;

pub mod outbound_migration;

pub mod asset_host_keys;

pub mod credential_restrictions;
pub mod oidc_replay;
pub mod vm_run_sequence;
pub mod vm_shell_sessions;
