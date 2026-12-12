use firemage_orm::vm_run_sequence as sequence;
use sea_orm::sea_query::ExprTrait;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set,
    sea_query::{Expr, OnConflict},
};

// The caller has authorized the VM and holds the transaction that also inserts its run.
pub(super) async fn allocate(db: &impl ConnectionTrait, vm_id: &str) -> anyhow::Result<i32> {
    sequence::Entity::insert(sequence::ActiveModel {
        vm_id: Set(vm_id.into()),
        number: Set(0),
    })
    .on_conflict(
        OnConflict::column(sequence::Column::VmId)
            .do_nothing()
            .to_owned(),
    )
    .exec_without_returning(db)
    .await?;
    let changed = sequence::Entity::update_many()
        .col_expr(
            sequence::Column::Number,
            Expr::col(sequence::Column::Number).add(1),
        )
        .filter(sequence::Column::VmId.eq(vm_id))
        .filter(sequence::Column::Number.lt(i32::MAX))
        .exec(db)
        .await?;
    firemage_errors::ensure_state!(changed.rows_affected == 1, "Job run number limit reached");
    Ok(sequence::Entity::find_by_id(vm_id)
        .one(db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Job run sequence disappeared"))?
        .number)
}
