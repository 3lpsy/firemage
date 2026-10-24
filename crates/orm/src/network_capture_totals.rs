use sea_orm::entity::prelude::*;

/// Scope is empty for Persistent VMs and the immutable run ID for Jobs.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "network_capture_totals")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub vm_id: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub scope: String,
    pub owner_id: String,
    pub allowed_bytes: i64,
    pub denied_bytes: i64,
    pub denied_packets: i64,
    pub rule_counters: String,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
