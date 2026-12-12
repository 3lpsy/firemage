use crate::access::{blocking, visible_vm};
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::Response,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire_vm_log::{VM_LOG_MAX_LIMIT, VmLogOrder, VmLogPage, VmLogQuery, VmLogSummary};

/// One page of a VM's log; filters are validated before the VM lookup.
pub async fn query(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<VmLogQuery>,
) -> Result<Json<VmLogPage>> {
    let filter = query.validate()?;
    let vm = visible_vm(&runtime, &identity, &id).await?;
    let logs = runtime.vm_logs().clone();
    Ok(Json(blocking(move || logs.query(&vm, &filter)).await?))
}

/// Per-source and per-level counts for the filter bar; reads the whole log.
pub async fn summary(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<VmLogQuery>,
) -> Result<Json<VmLogSummary>> {
    let filter = query.validate()?;
    let vm = visible_vm(&runtime, &identity, &id).await?;
    let logs = runtime.vm_logs().clone();
    Ok(Json(blocking(move || logs.summary(&vm, &filter)).await?))
}

/// Every matching record as JSON lines in the requested order, page by page; `limit` and
/// cursors only set where it starts.
pub async fn export(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<VmLogQuery>,
) -> Result<Response> {
    let mut filter = query.validate()?;
    filter.limit = VM_LOG_MAX_LIMIT;
    let vm = visible_vm(&runtime, &identity, &id).await?;
    let logs = runtime.vm_logs().clone();
    let stream = futures_util::stream::try_unfold(Some(filter), move |filter| {
        let (logs, vm) = (logs.clone(), vm.clone());
        async move {
            let Some(mut filter) = filter else {
                return Ok::<_, std::io::Error>(None);
            };
            let page = {
                let filter = filter.clone();
                tokio::task::spawn_blocking(move || logs.query(&vm, &filter))
                    .await
                    .map_err(std::io::Error::other)??
            };
            let mut text = String::new();
            for record in &page.records {
                text.push_str(&serde_json::to_string(record).map_err(std::io::Error::other)?);
                text.push('\n');
            }
            let next = page.next.map(|next| {
                match filter.order {
                    VmLogOrder::Asc => filter.after = Some(next),
                    VmLogOrder::Desc => filter.before = Some(next),
                }
                filter
            });
            Ok(Some((text, next)))
        }
    });
    let mut response = Response::new(Body::from_stream(stream));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"vm-log-{id}.jsonl\""))
            .map_err(anyhow::Error::from)?,
    );
    Ok(response)
}
