use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "credentials")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub user_id: String,
    #[sea_orm(unique)]
    pub token_hash: String,
    pub kind: String,
    pub name: String,
    pub expires_at: i64,
    /// A browser session's absolute end: activity slides `expires_at` up to it, never past.
    pub renewable_until: Option<i64>,
    /// `full` or `provision`; see `firemage_wire::ApiTokenScope`.
    pub scope: String,
    /// Unix time the credential was minted; null for credentials older than token rotation.
    pub created_at: Option<i64>,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
