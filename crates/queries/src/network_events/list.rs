use super::scoped;
use crate::DatabaseConnection;
use firemage_orm::network_events::{self, Column};
use firemage_wire::{NetworkEvent, NetworkEventFilter, NetworkEventList};
use sea_orm::sea_query::ExprTrait;
use sea_orm::{
    ColumnTrait, Condition, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    sea_query::{Expr, LikeExpr},
};

/// Escapes LIKE wildcards so the filter text matches literally.
fn like(text: &str) -> LikeExpr {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    LikeExpr::new(format!("%{escaped}%")).escape('\\')
}

/// Applies every filter but the cursor and limit; the caller validates the filter first.
pub(super) fn filtered(
    owner: &str,
    vm_id: &str,
    filter: &NetworkEventFilter,
) -> anyhow::Result<sea_orm::Select<network_events::Entity>> {
    filter.validate()?;
    let mut select = scoped(owner, vm_id, filter.run.as_deref())?;
    let kinds = filter.kinds()?;
    if !kinds.is_empty() {
        select = select.filter(Column::Kind.is_in(kinds.iter().map(|k| k.as_str())));
    }
    if let Some(protocol) = filter.protocol {
        select = select.filter(Column::Kind.eq("http"));
        let marker = Expr::cust("COALESCE(json_extract(detail, '$.protocol'), 'http')");
        select = select.filter(marker.eq(match protocol {
            firemage_wire::NetworkProtocol::Http => "http",
            firemage_wire::NetworkProtocol::WebSocket => "websocket",
        }));
    }
    if let Some(verdict) = filter.verdict {
        select = select.filter(Column::Verdict.eq(verdict.as_str()));
    }
    if let Some(q) = filter.q.as_deref().filter(|q| !q.is_empty()) {
        let pattern = like(q);
        select = select.filter(
            Condition::any()
                .add(Expr::col(Column::Host).like(pattern.clone()))
                .add(Expr::col(Column::SrcIp).like(pattern.clone()))
                .add(Expr::col(Column::DstIp).like(pattern.clone()))
                .add(Expr::col(Column::Path).like(pattern.clone()))
                .add(Expr::col(Column::Rule).like(pattern)),
        );
    }
    if let Some(port) = filter.port {
        select = select.filter(
            Condition::any()
                .add(Column::SrcPort.eq(i32::from(port)))
                .add(Column::DstPort.eq(i32::from(port))),
        );
    }
    if let Some(since) = filter.since {
        select = select.filter(Column::At.gte(since));
    }
    if let Some(until) = filter.until {
        select = select.filter(Column::At.lte(until));
    }
    Ok(select)
}

/// Newest first by id; `before` is a keyset cursor (`id <`). Flow rows carry their minute
/// bucket in `at`, so ordering by time would break the cursor.
pub async fn network_events(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    filter: &NetworkEventFilter,
) -> anyhow::Result<NetworkEventList> {
    let resource = NetworkEventFilter {
        run: filter.run.clone(),
        kind: filter.kind.clone(),
        ..Default::default()
    };
    let resource_total = filtered(owner, vm_id, &resource)?.count(db).await?;
    let total = filtered(owner, vm_id, filter)?.count(db).await?;
    let page = network_event_page(db, owner, vm_id, filter).await?;
    Ok(NetworkEventList {
        events: page.events,
        next_before: page.next_before,
        total,
        resource_total,
    })
}

/// A cursor page without the scope counts used by the interactive list.
#[derive(Debug, Default)]
pub struct NetworkEventPage {
    pub events: Vec<NetworkEvent>,
    pub next_before: Option<i64>,
}

/// Export reads only the next bounded page; filtering and ordering match the list.
pub async fn network_event_page(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    filter: &NetworkEventFilter,
) -> anyhow::Result<NetworkEventPage> {
    let mut select = filtered(owner, vm_id, filter)?;
    if let Some(before) = filter.before {
        select = select.filter(Column::Id.lt(before));
    }
    let limit = filter.limit();
    let mut rows = select
        .order_by_desc(Column::Id)
        .limit(u64::from(limit) + 1)
        .all(db)
        .await?;
    let next_before = if rows.len() > limit as usize {
        rows.truncate(limit as usize);
        rows.last().map(|row| row.id)
    } else {
        None
    };
    Ok(NetworkEventPage {
        events: rows.into_iter().map(super::event_view).collect(),
        next_before,
    })
}

/// Row count of one scope; the writer seeds its cap counter from it at session start.
pub async fn count_events_in_scope(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    run: Option<&str>,
) -> anyhow::Result<u64> {
    Ok(scoped(owner, vm_id, run)?.count(db).await?)
}
