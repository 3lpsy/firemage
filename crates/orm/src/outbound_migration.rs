use sea_orm::entity::prelude::*;
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "outbound_migration")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i32,
    pub version: i32,
    pub journal_digest: String,
    pub config_digest: String,
    pub completed: bool,
    pub snapshot_routes: String,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutboundMigration")
            .field("version", &self.version)
            .field("completed", &self.completed)
            .finish_non_exhaustive()
    }
}
