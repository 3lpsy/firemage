use sea_orm::entity::prelude::*;

/// A named shell session added to one VM; `command` is its JSON argv.
#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "vm_shell_sessions")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub vm_id: String,
    #[sea_orm(primary_key, auto_increment = false)]
    pub name: String,
    pub owner_id: String,
    pub command: String,
    pub user: Option<String>,
    pub cwd: Option<String>,
    pub created_at_ms: i64,
}

/// argv may carry credentials; it never prints.
impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VmShellSession")
            .field("vm_id", &self.vm_id)
            .field("name", &self.name)
            .field("owner_id", &self.owner_id)
            .field("user", &self.user)
            .field("cwd", &self.cwd)
            .field("created_at_ms", &self.created_at_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
