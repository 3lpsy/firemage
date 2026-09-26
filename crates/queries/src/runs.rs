use crate::DatabaseConnection;
use firemage_orm::vm_runs;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set,
    TransactionTrait,
};

/// Every lookup filters by owner and VM, so a run of another VM never resolves by id alone.
fn scoped(owner: &str, vm_id: &str) -> anyhow::Result<sea_orm::Select<vm_runs::Entity>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    Ok(vm_runs::Entity::find()
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::VmId.eq(vm_id)))
}

/// Records a new `starting` run numbered after the VM's latest one.
pub async fn insert_run(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    overrides: Option<String>,
) -> anyhow::Result<vm_runs::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    if let Some(overrides) = &overrides {
        let _: firemage_wire::RunOverrides = serde_json::from_str(overrides)?;
    }
    let tx = db.begin().await?;
    let latest = vm_runs::Entity::find()
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .order_by_desc(vm_runs::Column::Number)
        .limit(1)
        .one(&tx)
        .await?;
    let row = vm_runs::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        vm_id: Set(vm_id.into()),
        owner_id: Set(owner.into()),
        number: Set(latest.map_or(1, |run| run.number + 1)),
        state: Set("starting".into()),
        exit_code: Set(None),
        error: Set(None),
        started_at: Set(crate::now()),
        finished_at: Set(None),
        overrides: Set(overrides),
        disk_bytes: Set(0),
        network_rows: Set(0),
        network_bytes: Set(0),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}
pub async fn run(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    run_id: &str,
) -> anyhow::Result<vm_runs::Model> {
    firemage_wire::ensure_asset_id(run_id)?;
    scoped(owner, vm_id)?
        .filter(vm_runs::Column::Id.eq(run_id))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("run").into())
}
/// All runs of a VM, newest first.
pub async fn runs(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<Vec<vm_runs::Model>> {
    Ok(scoped(owner, vm_id)?
        .order_by_desc(vm_runs::Column::Number)
        .all(db)
        .await?)
}
/// The run that is not terminal, if any; the runtime lock keeps it to at most one.
pub async fn active_run(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<Option<vm_runs::Model>> {
    Ok(scoped(owner, vm_id)?
        .filter(vm_runs::Column::State.is_not_in(["stopped", "failed"]))
        .order_by_desc(vm_runs::Column::Number)
        .one(db)
        .await?)
}
pub async fn set_run_state(
    db: &DatabaseConnection,
    model: vm_runs::Model,
    state: firemage_wire::RunState,
    error: Option<String>,
    exit_code: Option<i32>,
    finished_at: Option<i64>,
    disk_bytes: Option<u64>,
) -> anyhow::Result<vm_runs::Model> {
    let mut active: vm_runs::ActiveModel = model.into();
    active.state = Set(state.as_str().into());
    active.error = Set(error);
    active.exit_code = Set(exit_code);
    active.finished_at = Set(finished_at);
    if let Some(bytes) = disk_bytes {
        active.disk_bytes = Set(i64::try_from(bytes).unwrap_or(i64::MAX));
    }
    Ok(active.update(db).await?)
}
/// Records the monitoring totals of a run when it closes.
pub async fn set_run_network_totals(
    db: &DatabaseConnection,
    run_id: &str,
    rows: u64,
    bytes: u64,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(run_id)?;
    vm_runs::Entity::update_many()
        .col_expr(
            vm_runs::Column::NetworkRows,
            sea_orm::sea_query::Expr::value(i64::try_from(rows).unwrap_or(i64::MAX)),
        )
        .col_expr(
            vm_runs::Column::NetworkBytes,
            sea_orm::sea_query::Expr::value(i64::try_from(bytes).unwrap_or(i64::MAX)),
        )
        .filter(vm_runs::Column::Id.eq(run_id))
        .exec(db)
        .await?;
    Ok(())
}
/// Deletes the listed runs of one VM; ids of other VMs or owners are ignored.
pub async fn delete_runs(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    ids: &[String],
) -> anyhow::Result<u64> {
    for id in ids {
        firemage_wire::ensure_asset_id(id)?;
    }
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    Ok(vm_runs::Entity::delete_many()
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .filter(vm_runs::Column::Id.is_in(ids.iter().map(String::as_str)))
        .exec(db)
        .await?
        .rows_affected)
}
pub async fn delete_vm_runs(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    vm_runs::Entity::delete_many()
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .exec(db)
        .await?;
    Ok(())
}
/// Wire view of a run row; a stored overrides document that no longer parses is omitted.
pub fn run_view(row: vm_runs::Model) -> firemage_wire::Run {
    firemage_wire::Run {
        id: row.id,
        vm_id: row.vm_id,
        number: u32::try_from(row.number).unwrap_or_default(),
        state: firemage_wire::RunState::parse(&row.state),
        exit_code: row.exit_code,
        error: row.error,
        started_at: row.started_at,
        finished_at: row.finished_at,
        overrides: row
            .overrides
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
        disk_bytes: u64::try_from(row.disk_bytes).unwrap_or_default(),
        network_rows: u64::try_from(row.network_rows).unwrap_or_default(),
        network_bytes: u64::try_from(row.network_bytes).unwrap_or_default(),
    }
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
