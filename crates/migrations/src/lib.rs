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
        ]
    }
}
