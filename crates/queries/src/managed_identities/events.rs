use firemage_orm::managed_identity_events as events;
use sea_orm::{ConnectionTrait, QueryOrder, QuerySelect, Set, TransactionTrait, prelude::*};

pub async fn record_identity_event(
    db: &DatabaseConnection,
    owner: &str,
    event: &firemage_wire::IdentityEvent,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    record_identity_event_in(&tx, owner, event).await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn record_identity_event_in(
    db: &impl ConnectionTrait,
    owner: &str,
    event: &firemage_wire::IdentityEvent,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(&event.id)?;
    for id in [&event.identity_id, &event.vm_id].into_iter().flatten() {
        firemage_wire::ensure_asset_id(id)?;
    }
    for text in [&event.action, &event.outcome, &event.reason] {
        firemage_wire::ensure_identity_text(text, 64, "event code")?;
    }
    firemage_wire::ensure_identity_text(&event.message, 8192, "event message")?;
    events::ActiveModel {
        id: Set(event.id.clone()),
        owner_id: Set(owner.into()),
        created_at: Set(event.occurred_at),
        identity_id: Set(event.identity_id.clone()),
        vm_id: Set(event.vm_id.clone()),
        outcome: Set(event.outcome.clone()),
        spec: Set(serde_json::to_string(event)?),
    }
    .insert(db)
    .await?;
    let stale = events::Entity::find()
        .filter(events::Column::OwnerId.eq(owner))
        .order_by_desc(events::Column::CreatedAt)
        .order_by_desc(events::Column::Id)
        .offset(10000)
        .limit(10000)
        .all(db)
        .await?;
    if !stale.is_empty() {
        events::Entity::delete_many()
            .filter(events::Column::OwnerId.eq(owner))
            .filter(events::Column::Id.is_in(stale.into_iter().map(|row| row.id)))
            .exec(db)
            .await?;
    }
    Ok(())
}
pub async fn identity_events_page(
    db: &DatabaseConnection,
    owner: &str,
    identity: Option<&str>,
    vm: Option<&str>,
    query: &firemage_wire::PageQuery,
    outcome: Option<&str>,
) -> anyhow::Result<firemage_wire::Page<firemage_wire::IdentityEvent>> {
    query.validate()?;
    firemage_wire::ensure_asset_id(owner)?;
    let mut select = events::Entity::find().filter(events::Column::OwnerId.eq(owner));
    if let Some(id) = identity {
        firemage_wire::ensure_asset_id(id)?;
        select = select.filter(events::Column::IdentityId.eq(id));
    }
    if let Some(id) = vm {
        firemage_wire::ensure_asset_id(id)?;
        select = select.filter(events::Column::VmId.eq(id));
    }
    let resource_total = select.clone().count(db).await?;
    if let Some(outcome) = outcome {
        firemage_wire::ensure_identity_text(outcome, 64, "event outcome")?;
        select = select.filter(events::Column::Outcome.eq(outcome));
    }
    if !query.search.is_empty() {
        select = select.filter(super::literal_contains(events::Column::Spec, &query.search));
    }
    let total = select.clone().count(db).await?;
    let rows = select
        .order_by_desc(events::Column::CreatedAt)
        .order_by_desc(events::Column::Id)
        .offset(query.offset(total))
        .limit(query.per_page)
        .all(db)
        .await?;
    let items = rows
        .into_iter()
        .map(|row| serde_json::from_str(&row.spec))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(firemage_wire::Page::new(
        items,
        total,
        resource_total,
        query,
    ))
}
