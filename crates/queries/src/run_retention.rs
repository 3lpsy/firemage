use crate::DatabaseConnection;
use firemage_orm::vm_runs;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, TransactionTrait};

/// Finished runs of one VM beyond the newest `keep`, oldest first; active runs never count.
/// The newest finished run is always kept, even for `keep == 0`, so numbering never reuses it.
pub async fn expired_runs(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    keep: u32,
) -> anyhow::Result<Vec<vm_runs::Model>> {
    let finished = crate::runs::scoped(owner, vm_id)?
        .filter(vm_runs::Column::State.is_in(["stopped", "failed"]))
        .order_by_desc(vm_runs::Column::Number)
        .all(db)
        .await?;
    let keep = usize::try_from(keep.max(1)).unwrap_or(usize::MAX);
    Ok(finished.into_iter().skip(keep).rev().collect())
}

/// Deletes one run's row with its monitoring rows and capture totals in one transaction.
pub async fn delete_run_records(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    run_id: &str,
) -> anyhow::Result<u64> {
    firemage_wire::ensure_asset_id(run_id)?;
    let tx = db.begin().await?;
    crate::delete_events(&tx, owner, vm_id, Some(run_id)).await?;
    let deleted = vm_runs::Entity::delete_many()
        .filter(vm_runs::Column::OwnerId.eq(owner))
        .filter(vm_runs::Column::VmId.eq(vm_id))
        .filter(vm_runs::Column::Id.eq(run_id))
        .exec(&tx)
        .await?
        .rows_affected;
    tx.commit().await?;
    Ok(deleted)
}

#[cfg(test)]
#[path = "tests/run_retention_tests.rs"]
mod tests;
