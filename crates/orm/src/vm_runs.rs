use sea_orm::entity::prelude::*;

/// One Job execution. `owner_id` is denormalized so every lookup scopes by owner without a join.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "vm_runs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub vm_id: String,
    pub owner_id: String,
    pub number: i32,
    pub state: String,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub overrides: Option<String>,
    pub disk_bytes: i64,
    pub network_rows: i64,
    pub network_bytes: i64,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
