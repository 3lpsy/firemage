mod addressing;
mod catalog_publication;
mod hardware;
mod lifecycle;
mod lifecycle_failure;
pub use hardware::HardwareActor;
mod manager;
mod memory_reclaim;
mod network;
mod network_identity;
mod network_recovery;
mod output_disk;
mod prepare;
mod process;
mod refresh;
mod runs;
mod stop_action;
mod stop_process;
mod sweep;
mod transition;
pub use manager::*;

mod duplicate;
mod edit;
pub use edit::{MountRetryConflict, VmEdit, VmRevisionConflict, VmUpdateDeferred};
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
pub use isolation::{
    ensure_reserved_range, ensure_trusted_path, executable, reserved_range_overlaps,
};
mod sockets;
pub use sockets::{ensure_socket_path_fits, socket_path};

mod image_cache;
mod launch;
mod registry;

mod catalog_alias;
mod kernel_import;
mod kernel_inventory;
mod kernels;

mod file_assets;
pub use file_assets::FileAssetDownload;

mod terminal;

mod logs;

mod secret_attachments;

mod guest_files;

mod snapshot_library;

mod stopped;

mod shell_connection;
mod shell_sessions;
mod web_shell;
pub use shell_connection::ShellConnection;
pub use shell_sessions::ShellSessionError;
pub use web_shell::NoMainTerminal;

mod netmon;
pub use netmon::CaptureActive;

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

mod rebuild;
mod rootfs;
mod volumes;

#[cfg(test)]
#[path = "tests/kernel_import_fixture.rs"]
mod catalog_transfer_fixture;

#[cfg(any(test, feature = "vmm-fixture"))]
#[path = "tests/vmm_fixture.rs"]
pub mod vmm_fixture;

mod shutdown;

mod managed_identities;
mod mount_diagnostics;

mod credential_runtime;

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
pub use update_admission::{
    OperationGate, OperationPermit, UpdateFreeze, spawn_blocking_operation, spawn_operation,
};
