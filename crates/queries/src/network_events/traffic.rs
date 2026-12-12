use crate::DatabaseConnection;
use firemage_orm::network_events::{self, Column};
use firemage_wire::{NetworkEventKind, Verdict, VmTraffic};
use sea_orm::sea_query::ExprTrait;
use sea_orm::{
    ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    sea_query::{Expr, Func, SimpleExpr},
};
use std::collections::HashMap;

/// Per-VM totals, top destinations (host, bytes) and the denied count of one window.
pub type TrafficTotals = (Vec<VmTraffic>, Vec<(String, u64)>, u64);

/// Per-VM totals and top destinations over `[since, until]` for an already owner-filtered VM
/// list (id, name); the caller builds the `NetworkTraffic` envelope.
pub async fn network_traffic(
    db: &DatabaseConnection,
    vms: &[(String, String)],
    since: i64,
    until: i64,
) -> anyhow::Result<TrafficTotals> {
    firemage_errors::ensure_valid!(since >= 0 && until >= since, "invalid traffic window");
    for (id, _) in vms {
        firemage_wire::ensure_asset_id(id)?;
    }
    if vms.is_empty() {
        return Ok((Vec::new(), Vec::new(), 0));
    }
    let ids: Vec<&str> = vms.iter().map(|(id, _)| id.as_str()).collect();
    let window = || {
        network_events::Entity::find()
            .filter(Column::VmId.is_in(ids.iter().copied()))
            .filter(Column::At.gte(since))
            .filter(Column::At.lte(until))
            .filter(Column::Kind.ne(NetworkEventKind::Marker.as_str()))
    };
    let denied = Expr::case(
        Expr::col(Column::Verdict).eq(Verdict::Denied.as_str()),
        Expr::val(1),
    )
    .finally(Expr::val(0));
    type Row = (String, Option<i64>, Option<i64>, Option<i64>, i64);
    let rows: Vec<Row> = window()
        .select_only()
        .column(Column::VmId)
        .column_as(Column::BytesIn.sum(), "bytes_in")
        .column_as(Column::BytesOut.sum(), "bytes_out")
        .column_as(SimpleExpr::from(Func::sum(denied)), "denied")
        .column_as(Column::Id.count(), "rows")
        .group_by(Column::VmId)
        .into_tuple()
        .all(db)
        .await?;
    let unsigned = |value: Option<i64>| std::cmp::max(value.unwrap_or_default(), 0) as u64;
    let rows: HashMap<_, _> = rows
        .into_iter()
        .map(|(id, bytes_in, bytes_out, denied, count)| (id, (bytes_in, bytes_out, denied, count)))
        .collect();
    let mut total_denied = 0;
    let mut per_vm = Vec::new();
    for (id, name) in vms {
        let found = rows.get(id);
        let (bytes_in, bytes_out, denied, count) = match found {
            Some((i, o, d, n)) => (unsigned(*i), unsigned(*o), unsigned(*d), *n as u64),
            None => (0, 0, 0, 0),
        };
        total_denied += denied;
        per_vm.push(VmTraffic {
            id: id.clone(),
            name: name.clone(),
            bytes_in,
            bytes_out,
            denied,
            rows: count,
            ..VmTraffic::default()
        });
    }
    let hosts: Vec<(String, Option<i64>)> = window()
        .select_only()
        .column(Column::Host)
        .column_as(
            SimpleExpr::from(Func::sum(
                Expr::col(Column::BytesIn).add(Expr::col(Column::BytesOut)),
            )),
            "bytes",
        )
        .filter(Column::Host.is_not_null())
        .group_by(Column::Host)
        .order_by_desc(Expr::cust("bytes"))
        .limit(10)
        .into_tuple()
        .all(db)
        .await?;
    let top = hosts
        .into_iter()
        .map(|(host, bytes)| (host, unsigned(bytes)))
        .collect();
    Ok((per_vm, top, total_denied))
}
