use sea_orm::entity::prelude::*;
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resource_sources")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub resource_kind: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub resource_id: String,
    pub owner_id: String,
    pub revision: i64,
    pub source: String,
    pub incarnation: String,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceSource")
            .field("resource_kind", &self.resource_kind)
            .field("resource_id", &self.resource_id)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}
