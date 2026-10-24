use firemage_orm::service_events::{self, Column};
use firemage_wire::{ServiceEvent, ServiceEventFilter, ServiceEventPage};
use sea_orm::{ConnectionTrait, QueryOrder, QuerySelect, Set, TransactionTrait, prelude::*};

pub async fn service_events(
    db: &DatabaseConnection,
    owner: &str,
    map: Option<&str>,
    filter: &ServiceEventFilter,
) -> anyhow::Result<ServiceEventPage> {
    firemage_wire::ensure_asset_id(owner)?;
    filter.ensure_valid()?;
    if let Some(map) = map {
        super::service_map(db, owner, map).await?;
    }
    if let Some(vm) = &filter.vm {
        crate::vm(db, owner, vm).await?;
        if let Some(run) = &filter.run {
            crate::run(db, owner, vm, run).await?;
        }
    } else {
        anyhow::ensure!(filter.run.is_none(), "run filter requires VM");
    }
    let mut query = service_events::Entity::find().filter(Column::OwnerId.eq(owner));
    if let Some(map) = map {
        query = query.filter(Column::ServiceMapId.eq(map));
    }
    let mut resource = query.clone();
    for (column, value) in [(Column::VmId, &filter.vm), (Column::RunId, &filter.run)] {
        if let Some(value) = value {
            resource = resource.filter(column.eq(value));
        }
    }
    let resource_total = resource.count(db).await?;
    for (column, value) in [
        (Column::VmId, &filter.vm),
        (Column::RunId, &filter.run),
        (Column::RouteId, &filter.route),
        (Column::Protocol, &filter.protocol),
        (Column::State, &filter.state),
    ] {
        if let Some(value) = value {
            query = query.filter(column.eq(value));
        }
    }
    if let Some(before) = filter.before {
        query = query.filter(Column::Id.lt(before));
    }
    let limit = u64::from(filter.limit.unwrap_or(100));
    let mut rows = query
        .order_by_desc(Column::Id)
        .limit(limit + 1)
        .all(db)
        .await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next_cursor = more.then(|| rows.last().map(|row| row.id)).flatten();
    let events = rows
        .into_iter()
        .map(|row| {
            let mut event: ServiceEvent = serde_json::from_str(&row.detail)?;
            event.id = row.id;
            anyhow::Ok(event)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ServiceEventPage {
        events,
        next_cursor,
        resource_total,
    })
}

pub async fn clear_service_events(
    db: &DatabaseConnection,
    owner: &str,
    map: &str,
) -> anyhow::Result<u64> {
    super::service_map(db, owner, map).await?;
    let tx = db.begin().await?;
    anyhow::ensure!(
        service_events::Entity::find()
            .filter(Column::OwnerId.eq(owner))
            .filter(Column::ServiceMapId.eq(map))
            .filter(Column::State.eq("open"))
            .one(&tx)
            .await?
            .is_none(),
        "cannot clear active service sessions"
    );
    let result = service_events::Entity::delete_many()
        .filter(Column::OwnerId.eq(owner))
        .filter(Column::ServiceMapId.eq(map))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(result.rows_affected)
}

pub async fn write_service_event(
    db: &DatabaseConnection,
    owner: &str,
    event: &ServiceEvent,
) -> anyhow::Result<()> {
    let map = super::service_map(db, owner, &event.service_map_id).await?;
    let definition: firemage_wire::ServiceMapDefinition = serde_json::from_str(&map.spec)?;
    let monitoring = definition.monitoring == firemage_wire::ServiceMonitoring::Metadata;
    if !monitoring && event.state == "open" {
        return Ok(());
    }
    firemage_wire::ensure_asset_id(&event.connection_id)?;
    ServiceEventFilter {
        protocol: Some(event.protocol.clone()),
        state: Some(event.state.clone()),
        ..Default::default()
    }
    .ensure_valid()?;
    anyhow::ensure!(
        event.generation > 0
            && event.started_at_ms >= 0
            && event.updated_at_ms >= event.started_at_ms,
        "invalid service event clock"
    );
    if let Some(vm) = &event.vm_id {
        crate::vm(db, owner, vm).await?;
        if let Some(run) = &event.run_id {
            crate::run(db, owner, vm, run).await?;
        }
    } else {
        anyhow::ensure!(
            event.run_id.is_none() && event.route_id.is_none(),
            "invalid service event scope"
        );
    }
    anyhow::ensure!(
        event.hostname.as_ref().is_none_or(|v| v.len() <= 253)
            && event.method.as_ref().is_none_or(|v| v.len() <= 32)
            && event
                .path
                .as_ref()
                .is_none_or(|v| v.len() <= 2048 && !v.contains('?'))
            && event
                .client_address
                .as_ref()
                .is_none_or(|v| v.parse::<std::net::SocketAddr>().is_ok()),
        "invalid service event metadata"
    );
    if let Some(reason) = &event.termination {
        anyhow::ensure!(
            [
                "peer-eof",
                "io-error",
                "idle-timeout",
                "cancelled",
                "process-exit",
                "denied",
                "unavailable"
            ]
            .contains(&reason.as_str()),
            "invalid service termination"
        );
    }
    let tx = db.begin().await?;
    let previous = service_events::Entity::find()
        .filter(Column::OwnerId.eq(owner))
        .filter(Column::ServiceMapId.eq(&event.service_map_id))
        .filter(Column::ConnectionId.eq(&event.connection_id))
        .one(&tx)
        .await?;
    if let Some(row) = previous {
        let old: ServiceEvent = serde_json::from_str(&row.detail)?;
        if old.state != "open"
            || old.generation != event.generation
            || old.vm_id != event.vm_id
            || old.run_id != event.run_id
            || old.route_id != event.route_id
            || old.started_at_ms != event.started_at_ms
            || old.updated_at_ms > event.updated_at_ms
            || old.bytes_in > event.bytes_in
            || old.bytes_out > event.bytes_out
        {
            return Ok(());
        }
        let mut active: service_events::ActiveModel = row.into();
        active.state = Set(event.state.clone());
        active.detail = Set(serde_json::to_string(event)?);
        active.update(&tx).await?;
    } else {
        if !monitoring {
            return Ok(());
        }
        let count = service_events::Entity::find()
            .filter(Column::OwnerId.eq(owner))
            .filter(Column::ServiceMapId.eq(&event.service_map_id))
            .count(&tx)
            .await?;
        if count >= 10000 {
            return Ok(());
        }
        service_events::ActiveModel {
            id: Default::default(),
            owner_id: Set(owner.into()),
            service_map_id: Set(event.service_map_id.clone()),
            route_id: Set(event.route_id.clone()),
            vm_id: Set(event.vm_id.clone()),
            run_id: Set(event.run_id.clone()),
            connection_id: Set(event.connection_id.clone()),
            protocol: Set(event.protocol.clone()),
            state: Set(event.state.clone()),
            detail: Set(serde_json::to_string(event)?),
        }
        .insert(&tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn interrupt_service_events(db: &impl ConnectionTrait) -> anyhow::Result<()> {
    for row in service_events::Entity::find()
        .filter(Column::State.eq("open"))
        .all(db)
        .await?
    {
        let mut event: ServiceEvent = serde_json::from_str(&row.detail)?;
        event.state = "interrupted".into();
        event.termination = Some("process-exit".into());
        let mut active: service_events::ActiveModel = row.into();
        active.state = Set(event.state.clone());
        active.detail = Set(serde_json::to_string(&event)?);
        active.update(db).await?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/events_tests.rs"]
mod tests;
