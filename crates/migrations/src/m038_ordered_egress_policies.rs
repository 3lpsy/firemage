use sea_orm_migration::{
    prelude::*,
    sea_orm::{ConnectionTrait, TransactionTrait},
};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let tx = manager.get_connection().begin().await?;
        let schema = SchemaManager::new(&tx);
        schema
            .rename_table(
                Table::rename()
                    .table(
                        Alias::new("vm_egress_policies"),
                        Alias::new("vm_egress_policies_legacy"),
                    )
                    .to_owned(),
            )
            .await?;
        schema
            .create_table(
                Table::create()
                    .table(Alias::new("vm_egress_policies"))
                    .col(ColumnDef::new(Alias::new("vm_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("policy_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("owner_id")).string().not_null())
                    .col(ColumnDef::new(Alias::new("position")).integer().not_null())
                    .primary_key(
                        Index::create()
                            .col(Alias::new("vm_id"))
                            .col(Alias::new("policy_id")),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from_tbl(Alias::new("vm_egress_policies"))
                            .from_col(Alias::new("vm_id"))
                            .from_col(Alias::new("owner_id"))
                            .to_tbl(Alias::new("vms"))
                            .to_col(Alias::new("id"))
                            .to_col(Alias::new("owner_id"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from_tbl(Alias::new("vm_egress_policies"))
                            .from_col(Alias::new("policy_id"))
                            .from_col(Alias::new("owner_id"))
                            .to_tbl(Alias::new("egress_policies"))
                            .to_col(Alias::new("id"))
                            .to_col(Alias::new("owner_id"))
                            .on_delete(ForeignKeyAction::Restrict),
                    )
                    .to_owned(),
            )
            .await?;
        let backend = tx.get_database_backend();
        let rows = tx
            .query_all_raw(
                backend.build(
                    &Query::select()
                        .columns(["id", "owner_id", "spec"].map(Alias::new))
                        .from(Alias::new("vms"))
                        .to_owned(),
                ),
            )
            .await?;
        for row in rows {
            let id: String = row.try_get("", "id")?;
            let owner: String = row.try_get("", "owner_id")?;
            let raw: String = row.try_get("", "spec")?;
            let mut spec: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|_| DbErr::Custom(format!("invalid VM specification: {id}")))?;
            let object = spec
                .as_object_mut()
                .ok_or_else(|| DbErr::Custom(format!("invalid VM specification: {id}")))?;
            if object.contains_key("egress_policies") && object.contains_key("egress_policy") {
                return Err(DbErr::Custom(format!(
                    "conflicting policy attachment fields: {id}"
                )));
            }
            let ids = match object.remove("egress_policy") {
                Some(serde_json::Value::String(value)) => vec![serde_json::Value::String(value)],
                Some(serde_json::Value::Null) | None => match object.get("egress_policies") {
                    Some(serde_json::Value::Array(ids)) => ids.clone(),
                    None => Vec::new(),
                    _ => {
                        return Err(DbErr::Custom(format!(
                            "invalid policy attachment list: {id}"
                        )));
                    }
                },
                _ => return Err(DbErr::Custom(format!("invalid policy attachment: {id}"))),
            };
            if ids.len() > 32 {
                return Err(DbErr::Custom(format!("too many policy attachments: {id}")));
            }
            let mut seen = std::collections::BTreeSet::new();
            for policy in &ids {
                let policy = policy
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| DbErr::Custom(format!("invalid policy ID: {id}")))?;
                if !seen.insert(policy) {
                    return Err(DbErr::Custom(format!("duplicate policy attachment: {id}")));
                }
            }
            object.insert("egress_policies".into(), ids.clone().into());
            for (position, policy) in ids.iter().enumerate() {
                let policy = policy
                    .as_str()
                    .ok_or_else(|| DbErr::Custom("invalid policy ID".into()))?;
                tx.execute_raw(
                    backend.build(
                        &Query::insert()
                            .into_table(Alias::new("vm_egress_policies"))
                            .columns(["vm_id", "policy_id", "owner_id", "position"].map(Alias::new))
                            .values_panic([
                                id.clone().into(),
                                policy.into(),
                                owner.clone().into(),
                                (position as i32).into(),
                            ])
                            .to_owned(),
                    ),
                )
                .await?;
            }
            tx.execute_raw(
                backend.build(
                    &Query::update()
                        .table(Alias::new("vms"))
                        .value(Alias::new("spec"), spec.to_string())
                        .and_where(Expr::col(Alias::new("id")).eq(id))
                        .to_owned(),
                ),
            )
            .await?;
        }
        schema
            .drop_table(
                Table::drop()
                    .table(Alias::new("vm_egress_policies_legacy"))
                    .to_owned(),
            )
            .await?;
        schema
            .create_index(
                Index::create()
                    .name("vm_egress_policies_policy")
                    .table(Alias::new("vm_egress_policies"))
                    .col(Alias::new("policy_id"))
                    .to_owned(),
            )
            .await?;
        schema
            .create_index(
                Index::create()
                    .name("vm_egress_policies_position")
                    .table(Alias::new("vm_egress_policies"))
                    .unique()
                    .col(Alias::new("vm_id"))
                    .col(Alias::new("position"))
                    .to_owned(),
            )
            .await?;
        tx.commit().await
    }

    async fn down(&self, _: &SchemaManager) -> Result<(), DbErr> {
        Err(DbErr::Custom(
            "ordered egress attachments require a pre-upgrade database backup to downgrade".into(),
        ))
    }
}
