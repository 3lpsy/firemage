pub use sea_orm_migration::MigratorTrait;
use sea_orm_migration::prelude::*;
mod m001_users;
mod m002_credentials;
mod m003_vms;
mod m004_networks;
mod m005_user_status;
mod m006_activity;
mod m007_secrets;
mod m008_kernel_aliases;
mod m009_file_assets;
mod m010_snapshots;
mod m011_upstream_proxies;
mod m012_egress_policies;
mod m013_vm_egress_policies;
mod m014_file_asset_storage;
mod m015_network_references;
mod m016_file_asset_updated_at;
mod m017_vm_runs;
mod m018_vm_kind;
mod m019_network_events;
mod m020_vm_runs_network_totals;
mod m021_mounts;
mod m022_mount_attachments;
mod m023_mount_grants;
mod m024_credential_providers;
mod m025_egress_policy_proxies;
mod m026_network_websocket_sessions;
mod m027_service_maps;
mod m028_service_events;
mod m029_run_effective_monitoring;
mod m030_network_capture_totals;
mod m031_hardware_devices;
mod m032_vm_hardware;
mod m033_hardware_events;
mod m034_usbmuxd_names;
mod m035_hardware_usb_leases;
mod m036_hardware_method_names;
mod m037_managed_identities;
mod m038_ordered_egress_policies;
mod m039_secret_sources;
mod m040_resource_sources;

pub struct Migrator;
#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m001_users::Migration),
            Box::new(m002_credentials::Migration),
            Box::new(m003_vms::Migration),
            Box::new(m004_networks::Migration),
            Box::new(m005_user_status::Migration),
            Box::new(m006_activity::Migration),
            Box::new(m007_secrets::Migration),
            Box::new(m008_kernel_aliases::Migration),
            Box::new(m009_file_assets::Migration),
            Box::new(m010_snapshots::Migration),
            Box::new(m011_upstream_proxies::Migration),
            Box::new(m012_egress_policies::Migration),
            Box::new(m013_vm_egress_policies::Migration),
            Box::new(m014_file_asset_storage::Migration),
            Box::new(m015_network_references::Migration),
            Box::new(m016_file_asset_updated_at::Migration),
            Box::new(m017_vm_runs::Migration),
            Box::new(m018_vm_kind::Migration),
            Box::new(m019_network_events::Migration),
            Box::new(m020_vm_runs_network_totals::Migration),
            Box::new(m021_mounts::Migration),
            Box::new(m022_mount_attachments::Migration),
            Box::new(m023_mount_grants::Migration),
            Box::new(m024_credential_providers::Migration),
            Box::new(m025_egress_policy_proxies::Migration),
            Box::new(m026_network_websocket_sessions::Migration),
            Box::new(m027_service_maps::Migration),
            Box::new(m028_service_events::Migration),
            Box::new(m029_run_effective_monitoring::Migration),
            Box::new(m030_network_capture_totals::Migration),
            Box::new(m031_hardware_devices::Migration),
            Box::new(m032_vm_hardware::Migration),
            Box::new(m033_hardware_events::Migration),
            Box::new(m034_usbmuxd_names::Migration),
            Box::new(m035_hardware_usb_leases::Migration),
            Box::new(m036_hardware_method_names::Migration),
            Box::new(m037_managed_identities::Migration),
            Box::new(m038_ordered_egress_policies::Migration),
            Box::new(m039_secret_sources::Migration),
            Box::new(m040_resource_sources::Migration),
            Box::new(m041_outbound_migration::Migration),
            Box::new(m042_secret_refresh_generations::Migration),
            Box::new(m043_asset_host_keys::Migration),
            Box::new(m044_oidc_replay::Migration),
            Box::new(m045_credential_restrictions::Migration),
            Box::new(m046_vm_run_sequence::Migration),
        ]
    }
}

mod m041_outbound_migration;
mod m042_secret_refresh_generations;

mod m043_asset_host_keys;
mod m044_oidc_replay;
mod m045_credential_restrictions;
mod m046_vm_run_sequence;
