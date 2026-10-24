use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "hardware_devices")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub alias: String,
    /// Serialized `HardwareMethod`; the column keeps its original name.
    #[sea_orm(column_name = "backend")]
    pub method: String,
    pub identity: String,
    pub lifetime: String,
    pub observation: String,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
