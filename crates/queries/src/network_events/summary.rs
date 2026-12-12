use super::scoped;
use crate::DatabaseConnection;
use firemage_orm::network_events::Column;
use firemage_wire::{NetworkEventKind, NetworkSummary, Verdict};
use sea_orm::sea_query::ExprTrait;
use sea_orm::{
    ColumnTrait, QueryFilter, QueryOrder, QuerySelect,
    sea_query::{Expr, Func, SimpleExpr},
};
use std::collections::BTreeMap;

/// Stored totals of one scope; the runtime merges live session counters and the policy.
pub async fn network_summary(
    db: &DatabaseConnection,
    owner: &str,
    vm_id: &str,
    run: Option<&str>,
) -> anyhow::Result<NetworkSummary> {
    let mut summary = NetworkSummary::default();
    let base = || scoped(owner, vm_id, run);
    let by_kind: Vec<(String, i64)> = base()?
        .select_only()
        .column(Column::Kind)
        .column_as(Column::Id.count(), "n")
        .group_by(Column::Kind)
        .into_tuple()
        .all(db)
        .await?;
    for (kind, n) in by_kind {
        summary.rows += n as u64;
        if kind == NetworkEventKind::Marker.as_str() {
            summary.markers = n as u64;
        }
        summary.by_kind.insert(kind, n as u64);
    }
    let by_verdict: Vec<(String, i64, Option<i64>)> = base()?
        .select_only()
        .column(Column::Verdict)
        .column_as(Column::Id.count(), "n")
        .column_as(
            SimpleExpr::from(Func::sum(
                Expr::col(Column::BytesIn).add(Expr::col(Column::BytesOut)),
            )),
            "bytes",
        )
        .filter(Column::Kind.ne(NetworkEventKind::Marker.as_str()))
        .group_by(Column::Verdict)
        .into_tuple()
        .all(db)
        .await?;
    for (verdict, n, bytes) in by_verdict {
        let bytes = std::cmp::max(bytes.unwrap_or_default(), 0) as u64;
        if verdict == Verdict::Allowed.as_str() || verdict == Verdict::Proxied.as_str() {
            summary.allowed_bytes += bytes;
        } else if verdict == Verdict::Denied.as_str() {
            summary.denied_bytes += bytes;
        }
        summary.by_verdict.insert(verdict, n as u64);
    }
    // Drop rows are minute buckets; their packet count lives in `detail.packets`.
    let denied: Option<Option<i64>> = base()?
        .select_only()
        .column_as(
            Expr::cust("CAST(SUM(COALESCE(json_extract(detail, '$.packets'), 1)) AS INTEGER)"),
            "packets",
        )
        .filter(Column::Verdict.eq(Verdict::Denied.as_str()))
        .filter(Column::Kind.ne(NetworkEventKind::Marker.as_str()))
        .into_tuple()
        .one(db)
        .await?;
    summary.denied_packets = std::cmp::max(denied.flatten().unwrap_or_default(), 0) as u64;
    let hosts: Vec<(String, Option<i64>)> = base()?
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
    summary.top_hosts = hosts
        .into_iter()
        .map(|(host, bytes)| (host, std::cmp::max(bytes.unwrap_or_default(), 0) as u64))
        .collect();
    let bounds: Option<(Option<i64>, Option<i64>)> = base()?
        .select_only()
        .column_as(Column::At.min(), "first")
        .column_as(Column::At.max(), "last")
        .into_tuple()
        .one(db)
        .await?;
    if let Some((first, last)) = bounds {
        summary.first_at = first;
        summary.last_at = last;
    }
    super::capture_totals(db, owner, vm_id, run)
        .await?
        .merge_into(&mut summary);
    Ok(summary)
}

/// Kind counts as a map, used by callers that only need the distribution.
pub fn kind_counts(summary: &NetworkSummary) -> BTreeMap<NetworkEventKind, u64> {
    summary
        .by_kind
        .iter()
        .filter_map(|(kind, n)| NetworkEventKind::parse(kind).ok().map(|k| (k, *n)))
        .collect()
}
