use firemage_orm::network_events;
use firemage_wire::{NetworkEvent, NetworkEventKind, Verdict};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};

/// Every lookup filters by owner and VM; `run` narrows to one run when given.
pub(super) fn scoped(
    owner: &str,
    vm_id: &str,
    run: Option<&str>,
) -> anyhow::Result<sea_orm::Select<network_events::Entity>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    let mut select = network_events::Entity::find()
        .filter(network_events::Column::OwnerId.eq(owner))
        .filter(network_events::Column::VmId.eq(vm_id));
    if let Some(run) = run {
        firemage_wire::ensure_asset_id(run)?;
        select = select.filter(network_events::Column::RunId.eq(run));
    }
    Ok(select)
}

fn port(value: Option<u16>) -> Option<i32> {
    value.map(i32::from)
}
fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Row to insert for one event; the caller stamps owner, VM and run.
pub fn event_row(
    owner: &str,
    vm_id: &str,
    run: Option<&str>,
    event: &NetworkEvent,
) -> anyhow::Result<network_events::ActiveModel> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(vm_id)?;
    if let Some(run) = run {
        firemage_wire::ensure_asset_id(run)?;
    }
    Ok(network_events::ActiveModel {
        id: sea_orm::ActiveValue::NotSet,
        owner_id: Set(owner.into()),
        vm_id: Set(vm_id.into()),
        run_id: Set(run.map(str::to_owned)),
        session_id: Set(
            firemage_wire::WebSocketSession::from_detail(event.detail.as_ref())?
                .map(|session| session.session_id),
        ),
        at: Set(event.at),
        kind: Set(event.kind.as_str().into()),
        proto: Set(event.proto.clone()),
        src_ip: Set(event.src.map(|ip| ip.to_string())),
        src_port: Set(port(event.src_port)),
        dst_ip: Set(event.dst.map(|ip| ip.to_string())),
        dst_port: Set(port(event.dst_port)),
        host: Set(event.host.clone()),
        method: Set(event.method.clone()),
        path: Set(event.path.clone()),
        status: Set(event.status.map(i32::from)),
        rule: Set(event.rule.clone()),
        verdict: Set(event.verdict.as_str().into()),
        reason: Set(event.reason.clone()),
        bytes_in: Set(signed(event.bytes_in)),
        bytes_out: Set(signed(event.bytes_out)),
        duration_ms: Set(event.duration_ms.map(signed)),
        headers: Set(event
            .headers
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?),
        detail: Set(event
            .detail
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?),
    })
}

/// Wire view of a stored row; malformed JSON columns read as absent.
pub fn event_view(row: network_events::Model) -> NetworkEvent {
    let unsigned = |value: i64| u64::try_from(value).unwrap_or_default();
    NetworkEvent {
        id: row.id,
        at: row.at,
        run: row.run_id,
        kind: NetworkEventKind::parse(&row.kind).unwrap_or(NetworkEventKind::Marker),
        proto: row.proto,
        src: row.src_ip.and_then(|ip| ip.parse().ok()),
        src_port: row.src_port.and_then(|p| u16::try_from(p).ok()),
        dst: row.dst_ip.and_then(|ip| ip.parse().ok()),
        dst_port: row.dst_port.and_then(|p| u16::try_from(p).ok()),
        host: row.host,
        method: row.method,
        path: row.path,
        status: row.status.and_then(|s| u16::try_from(s).ok()),
        rule: row.rule,
        verdict: Verdict::parse(&row.verdict),
        reason: row.reason,
        bytes_in: unsigned(row.bytes_in),
        bytes_out: unsigned(row.bytes_out),
        duration_ms: row.duration_ms.map(unsigned),
        headers: row
            .headers
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
        detail: row
            .detail
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok()),
    }
}
