use sea_orm::entity::prelude::*;

/// One network monitoring row; `owner_id` is denormalized so every lookup scopes by owner.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "network_events")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub owner_id: String,
    pub vm_id: String,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub at: i64,
    pub kind: String,
    pub proto: Option<String>,
    pub src_ip: Option<String>,
    pub src_port: Option<i32>,
    pub dst_ip: Option<String>,
    pub dst_port: Option<i32>,
    pub host: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub status: Option<i32>,
    pub rule: Option<String>,
    pub verdict: String,
    pub reason: Option<String>,
    pub bytes_in: i64,
    pub bytes_out: i64,
    pub duration_ms: Option<i64>,
    pub headers: Option<String>,
    pub detail: Option<String>,
}
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}
