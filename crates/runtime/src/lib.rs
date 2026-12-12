mod addressing;
mod lifecycle;
mod lifecycle_failure;
mod manager;
mod memory_reclaim;
mod misses;
mod network;
mod network_identity;
mod network_recovery;
mod outcome;
mod output_disk;
mod prepare;
mod refresh;
mod runs;
mod stop_action;
mod stop_process;
mod sweep;
mod transition;
pub use manager::*;

mod duplicate;
mod edit;
pub use edit::{MountRetryConflict, VmEdit, VmPlan, VmRevisionConflict, VmUpdateDeferred};
mod vm_config;
pub use vm_config::*;

mod attachments;
mod dispose;
mod egress;
mod egress_catalog;
mod egress_status;
mod firecracker_request;
mod networks;
mod seed;
mod workload;

mod snapshot;
mod snapshot_restore;

mod isolation;

mod image_cache;
mod launch;
mod registry;

mod kernel_import;
mod kernel_inventory;
mod kernels;

mod terminal;

mod logs;

mod secret_attachments;

mod guest_files;

mod snapshot_library;

mod stopped;

mod shell_connection;
mod shell_definitions;
mod shell_sessions;
mod web_shell;
pub use shell_connection::ShellConnection;
pub use shell_definitions::ShellSessionConflict;
pub use shell_sessions::ShellSessionError;
pub use web_shell::NoMainTerminal;

/// The body of an asset or kernel upload, staged before any catalog lock is taken.
pub use firemage_runtime_file_assets::{TooLarge, Upload};

mod mounts;

mod guest_control;
mod guest_transport;

mod mount_catalog;

mod mount_status;

mod mount_storage;
mod mount_storage_authorization;

mod outbound;

mod svcmap_catalog;

mod svcmap;

mod unix_tunnels;

mod seed_network;
mod seed_trust;

mod maintenance;
mod rebuild;
mod rootfs;
mod volumes;

#[cfg(test)]
mod catalog_transfer_fixture;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "vmm-fixture"))]
pub mod vmm_fixture;

mod shutdown;

mod identity_api;
mod mount_diagnostics;

mod credential_host;

mod oidc_outbound;
pub use oidc_outbound::OidcConnection;

mod resource_authorization;
mod resource_connection;

mod resource_source_view;
mod resource_transfer;

mod resource_revision;

mod socks_network;

mod egress_secrets;

mod metadata_routes;

mod route_migration;
pub use route_migration::RouteMigrationPlan;

mod resource_owner;

mod updater;

mod update_admission;
pub(crate) use firemage_runtime_host::{spawn_blocking_operation, spawn_operation};

mod host;

mod state_lock;
