use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "hardware_usb_leases")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub physical_key: String,
    pub owner_id: String,
    pub vm_id: String,
    pub grant_id: String,
    pub device_id: String,
    pub run_id: Option<String>,
    pub generation: i64,
    pub record: String,
    pub stage: String,
    pub error: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
