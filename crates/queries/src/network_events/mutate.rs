use super::scoped;
use crate::DatabaseConnection;
use firemage_orm::network_events::{self, Column};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};

/// SQLite binds at most 32766 values; 22 columns times 500 rows stays well under it.
const CHUNK: usize = 500;

/// Inserts every row in one transaction, chunked per statement.
pub async fn insert_events(
    db: &DatabaseConnection,
    rows: Vec<network_events::ActiveModel>,
) -> anyhow::Result<u64> {
    if rows.is_empty() {
        return Ok(0);
    }
    let count = rows.len() as u64;
    let tx = db.begin().await?;
    for chunk in rows.chunks(CHUNK) {
        network_events::Entity::insert_many(chunk.to_vec())
            .exec(&tx)
            .await?;
    }
    tx.commit().await?;
    Ok(count)
}

/// Clears one run, or the whole VM history when `run` is `None`.
pub async fn delete_events(
    db: &impl sea_orm::ConnectionTrait,
    owner: &str,
    vm_id: &str,
    run: Option<&str>,
) -> anyhow::Result<u64> {
    scoped(owner, vm_id, run)?;
    let mut delete = network_events::Entity::delete_many()
        .filter(Column::OwnerId.eq(owner))
        .filter(Column::VmId.eq(vm_id));
    if let Some(run) = run {
        delete = delete.filter(Column::RunId.eq(run));
    }
    super::delete_capture_totals(db, owner, vm_id, run).await?;
    Ok(delete.exec(db).await?.rows_affected)
}

/// VM delete cascade: every row of the VM, all runs included.
pub async fn delete_vm_events(
    db: &impl sea_orm::ConnectionTrait,
    owner: &str,
    vm_id: &str,
) -> anyhow::Result<u64> {
    delete_events(db, owner, vm_id, None).await
}

/// Administrator clear across every owner and VM.
pub async fn delete_all_events(db: &DatabaseConnection) -> anyhow::Result<u64> {
    firemage_orm::network_capture_totals::Entity::delete_many()
        .exec(db)
        .await?;
    Ok(network_events::Entity::delete_many()
        .exec(db)
        .await?
        .rows_affected)
}
