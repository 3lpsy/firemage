use sea_orm_migration::{
    prelude::*,
    sea_orm::{ConnectionTrait, TransactionTrait},
};
use serde_json::Value;

/// Stores an explicit top-level `kind` on every VM spec and retires `workload.mode`.
/// Rule: legacy mode wins, else a managed OCI rootfs is a Job and anything else Persistent.
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        rewrite(manager, false).await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        rewrite(manager, true).await
    }
}

fn is_managed_oci(spec: &Value) -> bool {
    spec["rootfs"]["kind"] == "oci" && Value::is_null(&spec["socket"])
}

/// Upgrade one spec in place; returns false when nothing changed.
pub(crate) fn upgrade(spec: &mut Value) -> bool {
    let legacy = match spec["workload"]["mode"].as_str() {
        Some("keep-alive" | "persistent") => Some("persistent"),
        Some("one-shot" | "job") => Some("job"),
        _ => None,
    };
    let mut changed = false;
    if spec.get("kind").is_none_or(Value::is_null) {
        let kind = legacy.unwrap_or(if is_managed_oci(spec) {
            "job"
        } else {
            "persistent"
        });
        spec["kind"] = Value::String(kind.into());
        changed = true;
    }
    if let Some(workload) = spec.get_mut("workload").and_then(Value::as_object_mut) {
        changed |= workload.remove("mode").is_some();
        if workload.get("command").is_none_or(Value::is_null) {
            spec.as_object_mut().map(|spec| spec.remove("workload"));
            changed = true;
        }
    }
    changed
}

/// Best-effort downgrade: OCI specs get their workload mode back, `kind` is removed.
pub(crate) fn downgrade(spec: &mut Value) -> bool {
    let Some(kind) = spec.get("kind").and_then(Value::as_str).map(str::to_owned) else {
        return false;
    };
    if is_managed_oci(spec) {
        let mode = if kind == "persistent" {
            "keep-alive"
        } else {
            "one-shot"
        };
        if !spec["workload"].is_object() {
            spec["workload"] = Value::Object(Default::default());
        }
        spec["workload"]["mode"] = Value::String(mode.into());
    }
    spec.as_object_mut().map(|spec| spec.remove("kind"));
    true
}

async fn rewrite(manager: &SchemaManager<'_>, reverse: bool) -> Result<(), DbErr> {
    let tx = manager.get_connection().begin().await?;
    let backend = tx.get_database_backend();
    let vms = tx
        .query_all_raw(
            backend.build(
                &Query::select()
                    .columns(["id", "spec"].map(Alias::new))
                    .from(Alias::new("vms"))
                    .to_owned(),
            ),
        )
        .await?;
    for row in vms {
        let id: String = row.try_get("", "id")?;
        let source: String = row.try_get("", "spec")?;
        let mut spec: Value = serde_json::from_str(&source).map_err(|_| {
            DbErr::Custom(format!(
                "invalid VM configuration during kind migration: {id}"
            ))
        })?;
        let changed = if reverse {
            downgrade(&mut spec)
        } else {
            upgrade(&mut spec)
        };
        if !changed {
            continue;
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
    tx.commit().await
}
