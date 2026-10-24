use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "service_events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub owner_id: String,
    pub service_map_id: String,
    pub route_id: Option<String>,
    pub vm_id: Option<String>,
    pub run_id: Option<String>,
    pub connection_id: String,
    pub protocol: String,
    pub state: String,
    pub detail: String,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
