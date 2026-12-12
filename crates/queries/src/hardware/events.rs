use firemage_orm::hardware_events::{self, Column};
use firemage_wire::HardwareEvent;
use sea_orm::{QueryOrder, QuerySelect, Set, TransactionTrait, prelude::*};

pub async fn hardware_events(
    db: &DatabaseConnection,
    owner: &str,
    filter: &firemage_wire::HardwareEventFilter,
) -> anyhow::Result<firemage_wire::HardwareEventPage> {
    hardware_events_scoped(db, Some(owner), filter).await
}

/// None is reserved for an authenticated host administrator, never a request field.
pub async fn hardware_events_scoped(
    db: &DatabaseConnection,
    owner: Option<&str>,
    filter: &firemage_wire::HardwareEventFilter,
) -> anyhow::Result<firemage_wire::HardwareEventPage> {
    if let Some(owner) = owner {
        firemage_wire::ensure_asset_id(owner)?;
    }
    let limit = filter.limit.unwrap_or(100);
    firemage_errors::ensure_valid!(
        (1..=500).contains(&limit) && filter.before.is_none_or(|id| id > 0),
        "invalid hardware event pagination"
    );
    let mut query = hardware_events::Entity::find();
    if let Some(owner) = owner {
        query = query.filter(Column::OwnerId.eq(owner));
    }
    if let Some(vm) = filter.vm {
        let row = firemage_orm::vms::Entity::find_by_id(vm.to_string())
            .one(db)
            .await?
            .ok_or(crate::NotFound("VM"))?;
        let owner = owner.unwrap_or(&row.owner_id);
        crate::vm(db, owner, &vm.to_string()).await?;
        query = query.filter(Column::VmId.eq(vm.to_string()));
        if let Some(run) = filter.run {
            crate::run(db, owner, &vm.to_string(), &run.to_string()).await?;
            query = query.filter(Column::RunId.eq(run.to_string()));
        }
    } else {
        firemage_errors::ensure_valid!(filter.run.is_none(), "hardware run filter requires VM");
    }
    if let Some(device) = filter.device {
        query = query.filter(Column::DeviceId.eq(device.to_string()));
    }
    if let Some(before) = filter.before {
        query = query.filter(Column::Id.lt(before));
    }
    let mut rows = query
        .order_by_desc(Column::Id)
        .limit(u64::from(limit) + 1)
        .all(db)
        .await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next_cursor = if more {
        rows.last().map(|row| row.id)
    } else {
        None
    };
    let events = rows
        .into_iter()
        .map(|row| Ok(serde_json::from_str(&row.detail)?))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(firemage_wire::HardwareEventPage {
        events,
        next_cursor,
    })
}

pub async fn write_hardware_event(
    db: &DatabaseConnection,
    owner: &str,
    event: &HardwareEvent,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !event.id.is_nil() && event.generation > 0 && event.started_at_ms >= 0,
        "invalid hardware event"
    );
    crate::vm(db, owner, &event.vm_id.to_string()).await?;
    if let Some(run) = event.run_id {
        crate::run(db, owner, &event.vm_id.to_string(), &run.to_string()).await?;
    }
    let tx = db.begin().await?;
    let row = super::vm_hardware(&tx, owner, &event.vm_id.to_string())
        .await?
        .ok_or(crate::NotFound("VM hardware"))?;
    let grants: firemage_wire::HardwareGrants = serde_json::from_str(&row.desired)?;
    if !grants.recording {
        return Ok(());
    }
    let count = hardware_events::Entity::find()
        .filter(Column::OwnerId.eq(owner))
        .filter(Column::VmId.eq(event.vm_id.to_string()))
        .count(&tx)
        .await?;
    if count >= 10000 {
        let oldest = hardware_events::Entity::find()
            .filter(Column::OwnerId.eq(owner))
            .filter(Column::VmId.eq(event.vm_id.to_string()))
            .order_by_asc(Column::Id)
            .limit(100)
            .all(&tx)
            .await?;
        hardware_events::Entity::delete_many()
            .filter(Column::OwnerId.eq(owner))
            .filter(Column::VmId.eq(event.vm_id.to_string()))
            .filter(Column::Id.is_in(oldest.into_iter().map(|row| row.id)))
            .exec(&tx)
            .await?;
    }
    hardware_events::ActiveModel {
        id: Default::default(),
        event_id: Set(event.id.to_string()),
        owner_id: Set(owner.into()),
        vm_id: Set(event.vm_id.to_string()),
        run_id: Set(event.run_id.map(|id| id.to_string())),
        device_id: Set(event.device_id.map(|id| id.to_string())),
        detail: Set(serde_json::to_string(event)?),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
