use sea_orm::entity::prelude::*;
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "snapshots")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub owner_id: String,
    pub alias: String,
    pub source_vm_id: Option<String>,
    pub source_vm_name: String,
    pub created_at: i64,
    pub size_bytes: i64,
    pub expanded_bytes: i64,
    pub sha256: String,
    pub trusted: bool,
    pub manifest: String,
}
/// `manifest` holds the source VM spec; it never prints.
impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("id", &self.id)
            .field("owner_id", &self.owner_id)
            .field("alias", &self.alias)
            .field("source_vm_id", &self.source_vm_id)
            .field("created_at", &self.created_at)
            .field("size_bytes", &self.size_bytes)
            .field("sha256", &self.sha256)
            .field("trusted", &self.trusted)
            .finish_non_exhaustive()
    }
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
