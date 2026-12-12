use firemage_orm::{vm_hardware as binding, vms};
use sea_orm::{TransactionTrait, prelude::*};

/// Lifecycle-only lookup. Callers must fence an old owner before reconciling this row.
pub async fn hardware_row(
    db: &impl ConnectionTrait,
    vm: &str,
) -> anyhow::Result<Option<binding::Model>> {
    firemage_wire::ensure_asset_id(vm)?;
    Ok(binding::Entity::find_by_id(vm).one(db).await?)
}
pub async fn reset_hardware_owner(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
) -> anyhow::Result<binding::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm)?;
    let tx = db.begin().await?;
    vms::Entity::find_by_id(vm)
        .filter(vms::Column::OwnerId.eq(owner))
        .one(&tx)
        .await?
        .ok_or(crate::NotFound("VM"))?;
    let row = hardware_row(&tx, vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    firemage_errors::ensure_state!(row.owner_id != owner, "hardware owner has not changed");
    let revision = row
        .revision
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("hardware revision exhausted"))?;
    let generation = row
        .generation
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("hardware generation exhausted"))?;
    let changed = binding::Entity::update_many()
        .col_expr(binding::Column::OwnerId, Expr::value(owner))
        .col_expr(
            binding::Column::Desired,
            Expr::value(serde_json::to_string(
                &firemage_wire::HardwareGrants::default(),
            )?),
        )
        .col_expr(binding::Column::Revision, Expr::value(revision))
        .col_expr(binding::Column::Generation, Expr::value(generation))
        .col_expr(binding::Column::Pending, Expr::value(true))
        .col_expr(binding::Column::Error, Expr::value(Option::<String>::None))
        .col_expr(
            binding::Column::UpdatedAtMs,
            Expr::value(crate::now() * 1000),
        )
        .filter(binding::Column::VmId.eq(vm))
        .filter(binding::Column::OwnerId.eq(&row.owner_id))
        .filter(binding::Column::Revision.eq(row.revision))
        .filter(binding::Column::Generation.eq(row.generation))
        .exec(&tx)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "hardware authorization changed");
    let row = hardware_row(&tx, vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    tx.commit().await?;
    Ok(row)
}
pub async fn begin_hardware_generation(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    expected_generation: i64,
) -> anyhow::Result<binding::Model> {
    let tx = db.begin().await?;
    super::vm_hardware(&tx, owner, vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    anyhow::ensure!(expected_generation > 0, "invalid hardware generation");
    let generation = expected_generation
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("hardware generation exhausted"))?;
    let changed = binding::Entity::update_many()
        .col_expr(binding::Column::Generation, Expr::value(generation))
        .col_expr(binding::Column::Pending, Expr::value(true))
        .col_expr(binding::Column::Error, Expr::value(Option::<String>::None))
        .col_expr(
            binding::Column::UpdatedAtMs,
            Expr::value(crate::now() * 1000),
        )
        .filter(binding::Column::VmId.eq(vm))
        .filter(binding::Column::OwnerId.eq(owner))
        .filter(binding::Column::Generation.eq(expected_generation))
        .exec(&tx)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "hardware authorization changed");
    let row = hardware_row(&tx, vm)
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    tx.commit().await?;
    Ok(row)
}
