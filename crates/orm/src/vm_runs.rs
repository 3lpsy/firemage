use sea_orm::entity::prelude::*;

/// One Job execution. `owner_id` is denormalized so every lookup scopes by owner without a join.
#[derive(Clone, PartialEq, DeriveEntityModel)]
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
    pub effective_monitoring: Option<String>,
    pub disk_bytes: i64,
    pub network_rows: i64,
    pub network_bytes: i64,
}
/// `overrides` holds environment values, userdata and metadata; it never prints.
impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VmRun")
            .field("id", &self.id)
            .field("vm_id", &self.vm_id)
            .field("owner_id", &self.owner_id)
            .field("number", &self.number)
            .field("state", &self.state)
            .field("exit_code", &self.exit_code)
            .field("error", &self.error)
            .field("started_at", &self.started_at)
            .field("finished_at", &self.finished_at)
            .finish_non_exhaustive()
    }
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
