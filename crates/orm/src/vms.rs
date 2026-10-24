use sea_orm::entity::prelude::*;

#[derive(Clone, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "vms")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub spec: String,
    pub state: String,
    pub error: Option<String>,
    #[sea_orm(unique)]
    pub socket: String,
    pub pid: Option<i32>,
    pub process_start: Option<String>,
}
/// `spec` holds environment values, userdata and metadata; it never prints.
impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vm")
            .field("id", &self.id)
            .field("owner_id", &self.owner_id)
            .field("name", &self.name)
            .field("state", &self.state)
            .field("error", &self.error)
            .field("socket", &self.socket)
            .field("pid", &self.pid)
            .field("process_start", &self.process_start)
            .finish_non_exhaustive()
    }
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
