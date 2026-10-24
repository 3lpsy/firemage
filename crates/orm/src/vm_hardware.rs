use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "vm_hardware")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub vm_id: String,
    pub owner_id: String,
    pub desired: String,
    pub endpoints: String,
    pub revision: i64,
    pub generation: i64,
    /// Next synthetic usbmuxd DeviceID; the column keeps its original name.
    #[sea_orm(column_name = "usb_id_high_water")]
    pub usbmuxd_id_high_water: i64,
    pub pending: bool,
    pub error: Option<String>,
    pub updated_at_ms: i64,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
