use crate::DatabaseConnection;
use firemage_orm::network_events::{self, Column};
use firemage_wire::{
    NetworkEvent, NetworkEventKind, WebSocketSession, WebSocketState, WebSocketTermination,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait, sea_query::Expr,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSocketWrite {
    Inserted,
    Updated,
    Ignored,
}

/// Replaces cumulative session values in one scoped row; stale or terminal updates cannot reopen it.
pub async fn write_websocket_event(
    db: &DatabaseConnection,
    owner: &str,
    vm: &str,
    run: Option<&str>,
    event: &NetworkEvent,
    allow_insert: bool,
) -> anyhow::Result<WebSocketWrite> {
    let session = WebSocketSession::from_detail(event.detail.as_ref())?
        .ok_or_else(|| anyhow::anyhow!("WebSocket session required"))?;
    anyhow::ensure!(
        event.kind == NetworkEventKind::Http
            && event.status == Some(101)
            && event.at == session.started_at_ms,
        "invalid WebSocket network event"
    );
    let active = super::event_row(owner, vm, run, event)?;
    crate::vm(db, owner, vm).await?;
    if let Some(run) = run {
        crate::run(db, owner, vm, run).await?;
    }
    let tx = db.begin().await?;
    let row = network_events::Entity::find()
        .filter(Column::OwnerId.eq(owner))
        .filter(Column::VmId.eq(vm))
        .filter(Column::SessionId.eq(&session.session_id))
        .one(&tx)
        .await?;
    let outcome = if let Some(row) = row {
        let stored = super::event_view(row.clone());
        let previous = WebSocketSession::from_detail(stored.detail.as_ref())?
            .ok_or_else(|| anyhow::anyhow!("stored WebSocket session missing"))?;
        if row.run_id.as_deref() != run
            || previous.is_terminal()
            || session.revision <= previous.revision
            || session.started_at_ms != previous.started_at_ms
            || session.updated_at_ms < previous.updated_at_ms
            || event.bytes_in < stored.bytes_in
            || event.bytes_out < stored.bytes_out
            || event.duration_ms < stored.duration_ms
        {
            WebSocketWrite::Ignored
        } else {
            let field = |column| {
                active
                    .get(column)
                    .into_value()
                    .ok_or_else(|| anyhow::anyhow!("WebSocket update is missing a session field"))
            };
            let mut update = network_events::Entity::update_many()
                .col_expr(Column::BytesIn, Expr::value(field(Column::BytesIn)?))
                .col_expr(Column::BytesOut, Expr::value(field(Column::BytesOut)?))
                .col_expr(Column::DurationMs, Expr::value(field(Column::DurationMs)?))
                .col_expr(Column::Detail, Expr::value(field(Column::Detail)?))
                .filter(Column::Id.eq(row.id))
                .filter(Column::OwnerId.eq(owner))
                .filter(Column::VmId.eq(vm))
                .filter(Column::SessionId.eq(&session.session_id));
            update = match run {
                Some(run) => update.filter(Column::RunId.eq(run)),
                None => update.filter(Column::RunId.is_null()),
            };
            update.exec(&tx).await?;
            WebSocketWrite::Updated
        }
    } else if allow_insert {
        network_events::Entity::insert(active).exec(&tx).await?;
        WebSocketWrite::Inserted
    } else {
        WebSocketWrite::Ignored
    };
    tx.commit().await?;
    Ok(outcome)
}

/// Called only while Engine holds the exclusive data-directory lock, before any session starts.
pub async fn interrupt_websocket_events(db: &DatabaseConnection) -> anyhow::Result<u64> {
    let mut changed = 0;
    let mut after = 0;
    loop {
        let rows = network_events::Entity::find()
            .filter(Column::SessionId.is_not_null())
            .filter(Column::Id.gt(after))
            .order_by_asc(Column::Id)
            .limit(500)
            .all(db)
            .await?;
        if rows.is_empty() {
            return Ok(changed);
        }
        for row in rows {
            after = row.id;
            let mut event = super::event_view(row.clone());
            let Some(mut session) = WebSocketSession::from_detail(event.detail.as_ref())? else {
                continue;
            };
            if session.is_terminal() {
                continue;
            }
            session.state = WebSocketState::Interrupted;
            session.termination = Some(WebSocketTermination::ProcessExit);
            session.revision = session.revision.saturating_add(1).min(i64::MAX as u64);
            let detail = event
                .detail
                .as_mut()
                .and_then(serde_json::Value::as_object_mut)
                .ok_or_else(|| anyhow::anyhow!("stored WebSocket session detail is missing"))?;
            detail.insert("websocket".into(), serde_json::to_value(session)?);
            let result = network_events::Entity::update_many()
                .col_expr(
                    Column::Detail,
                    Expr::value(serde_json::to_string(&event.detail)?),
                )
                .filter(Column::Id.eq(row.id))
                .filter(Column::OwnerId.eq(row.owner_id))
                .filter(Column::VmId.eq(row.vm_id))
                .exec(db)
                .await?;
            changed += result.rows_affected;
        }
    }
}
