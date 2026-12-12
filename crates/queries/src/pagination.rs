use firemage_orm::{file_assets, vms};
use firemage_wire::{Page, PageQuery, VmInventorySummary};
use sea_orm::{PaginatorTrait, QueryOrder, QuerySelect, TransactionTrait, prelude::*};

pub async fn vm_page(
    db: &DatabaseConnection,
    owner: Option<&str>,
    page: &PageQuery,
    state: &str,
    kind: &str,
) -> anyhow::Result<(Page<vms::Model>, VmInventorySummary)> {
    vm_page_with_stops(db, owner, page, state, kind, &[]).await
}

/// Stop admission is visible before its owner can acquire the VM lock and persist the state.
pub async fn vm_page_with_stops(
    db: &DatabaseConnection,
    owner: Option<&str>,
    page: &PageQuery,
    state: &str,
    kind: &str,
    stopping: &[String],
) -> anyhow::Result<(Page<vms::Model>, VmInventorySummary)> {
    page.validate()?;
    firemage_errors::ensure_valid!(
        [
            "", "defined", "ready", "starting", "running", "stopping", "paused", "stopped",
            "failed", "unknown"
        ]
        .contains(&state),
        "invalid VM state filter"
    );
    firemage_errors::ensure_valid!(
        ["", "persistent", "job"].contains(&kind),
        "invalid VM kind filter"
    );
    for id in stopping {
        firemage_wire::ensure_asset_id(id)?;
    }
    let tx = db.begin().await?;
    let mut base = vms::Entity::find();
    if let Some(owner) = owner {
        firemage_wire::ensure_asset_id(owner)?;
        base = base.filter(vms::Column::OwnerId.eq(owner));
    }
    let resource_total = base.clone().count(&tx).await?;
    let running = base
        .clone()
        .filter(vm_state("running", stopping))
        .count(&tx)
        .await?;
    let summary = base
        .clone()
        .select_only()
        .expr_as(
            Expr::cust("COALESCE(SUM(COALESCE(json_extract(spec, '$.vcpus'), 1)), 0)"),
            "vcpus",
        )
        .expr_as(
            Expr::cust("COALESCE(SUM(COALESCE(json_extract(spec, '$.memory_mib'), 256)), 0)"),
            "memory_mib",
        )
        .into_tuple::<(i64, i64)>()
        .one(&tx)
        .await?
        .unwrap_or_default();
    let mut filtered = base;
    if !page.search.is_empty() {
        filtered = filtered.filter(Expr::cust_with_values(
            "instr(lower(name), lower(?)) > 0",
            [&page.search],
        ));
    }
    if !state.is_empty() {
        filtered = filtered.filter(vm_state(state, stopping));
    }
    if !kind.is_empty() {
        filtered = filtered.filter(Expr::cust_with_values(
            "COALESCE(json_extract(spec, '$.kind'), 'persistent') = ?",
            [kind],
        ));
    }
    let total = filtered.clone().count(&tx).await?;
    let items = filtered
        .order_by_asc(vms::Column::Name)
        .order_by_asc(vms::Column::Id)
        .offset(page.offset(total))
        .limit(page.per_page)
        .all(&tx)
        .await?;
    tx.commit().await?;
    Ok((
        Page::new(items, total, resource_total, page),
        VmInventorySummary {
            running,
            vcpus: summary.0.max(0) as u64,
            memory_mib: summary.1.max(0) as u64,
        },
    ))
}

fn vm_state(state: &str, stopping: &[String]) -> sea_orm::sea_query::SimpleExpr {
    use sea_orm::sea_query::ExprTrait;

    let stored = vms::Column::State.eq(state);
    if stopping.is_empty() {
        return stored;
    }
    if state == "stopping" {
        stored.or(vms::Column::Id.is_in(stopping.iter().cloned()))
    } else {
        stored.and(vms::Column::Id.is_not_in(stopping.iter().cloned()))
    }
}

pub async fn file_asset_page(
    db: &DatabaseConnection,
    owner: &str,
    page: &PageQuery,
) -> anyhow::Result<Page<file_assets::Model>> {
    page.validate()?;
    firemage_wire::ensure_asset_id(owner)?;
    let tx = db.begin().await?;
    let base = file_assets::Entity::find().filter(file_assets::Column::OwnerId.eq(owner));
    let resource_total = base.clone().count(&tx).await?;
    let (filtered, total) = if page.search.is_empty() {
        (base, resource_total)
    } else {
        let (ids, total) = crate::catalog_usage::matching_asset_ids(&tx, owner, page).await?;
        (base.filter(file_assets::Column::Id.is_in(ids)), total)
    };
    let items = filtered
        .order_by_asc(file_assets::Column::Alias)
        .order_by_asc(file_assets::Column::Id)
        .offset(if page.search.is_empty() {
            page.offset(total)
        } else {
            0
        })
        .limit(page.per_page)
        .all(&tx)
        .await?;
    tx.commit().await?;
    Ok(Page::new(items, total, resource_total, page))
}

pub async fn activity_page(
    db: &DatabaseConnection,
    actor: Option<&str>,
    page: &PageQuery,
) -> anyhow::Result<Page<firemage_wire::ActivityEntry>> {
    use firemage_orm::activity;
    page.validate()?;
    let tx = db.begin().await?;
    let mut query = activity::Entity::find();
    if let Some(actor) = actor {
        query = query.filter(activity::Column::ActorId.eq(actor));
    }
    let total = query.clone().count(&tx).await?;
    let items = query
        .order_by_desc(activity::Column::At)
        .order_by_desc(activity::Column::Id)
        .offset(page.offset(total))
        .limit(page.per_page)
        .all(&tx)
        .await?
        .into_iter()
        .map(|row| firemage_wire::ActivityEntry {
            id: row.id,
            at: row.at,
            actor: row.actor,
            action: row.action,
            resource: row.resource,
        })
        .collect();
    tx.commit().await?;
    Ok(Page::new(items, total, total, page))
}

#[cfg(test)]
mod tests;
