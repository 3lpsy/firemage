use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use firemage_wire::NetworkTraffic;
use serde::Deserialize;

#[derive(Default, Deserialize)]
pub struct WindowQuery {
    since: Option<i64>,
    until: Option<i64>,
}

/// Per-network totals over a window (ms); non-admins only see their own VMs.
pub async fn traffic(
    identity: Identity,
    State(app): State<App>,
    Path(name): Path<String>,
    Query(query): Query<WindowQuery>,
) -> Result<Json<NetworkTraffic>> {
    crate::ensure!(
        query.since.is_none_or(|v| v >= 0) && query.until.is_none_or(|v| v >= 0),
        "since and until must be non-negative milliseconds"
    );
    let until = query
        .until
        .unwrap_or_else(|| firemage_queries::now() * 1000);
    let since = query.since.unwrap_or(until - 3_600_000).max(0);
    crate::ensure!(until >= since, "until must not precede since");
    Ok(Json(
        app.runtime
            .network_traffic(identity.owner_scope(), &name, since, until)
            .await?,
    ))
}
