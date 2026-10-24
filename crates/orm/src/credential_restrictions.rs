use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "credential_restrictions")]
pub struct Model {
    pub owner_id: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub vm_id: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub identity_id: String,
    pub process_start: String,
    // No token means locked; a token with no deadline is an indefinite unlock.
    pub unlock_token: Option<String>,
    pub expires_at_ns: Option<i64>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
