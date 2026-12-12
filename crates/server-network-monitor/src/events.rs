use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, header},
    response::Response,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{NetworkEventFilter, NetworkEventList, NetworkSummary};
use serde::Deserialize;

const EXPORT_MAX_ROWS: u64 = 100_000;
const EXPORT_PAGE: u32 = 1000;

/// Owner or administrator reads; every filter is validated before the lookup.
pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(filter): Query<NetworkEventFilter>,
) -> Result<Json<NetworkEventList>> {
    filter.validate()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        runtime
            .netmon()
            .network_events(&owner, &id, &filter)
            .await?,
    ))
}

#[derive(Default, Deserialize)]
pub struct RunQuery {
    pub run: Option<String>,
}
pub async fn summary(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<RunQuery>,
) -> Result<Json<NetworkSummary>> {
    let run = firemage_server_extractors::run_param(&query.run)?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        runtime.netmon().network_summary(&owner, &id, run).await?,
    ))
}

/// JSON lines of the filtered rows, newest first, streamed page by page up to 100k rows.
pub async fn export(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(filter): Query<NetworkEventFilter>,
) -> Result<Response> {
    filter.validate()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let mut filter = filter;
    filter.limit = Some(EXPORT_PAGE);
    // The first page is fetched here so a bad scope answers with a status, not a broken stream.
    let first = runtime
        .netmon()
        .network_event_page(&owner, &id, &filter)
        .await?;
    let stream = futures_util::stream::try_unfold(
        (Some(first), 0u64, filter, owner, id.clone()),
        move |(page, sent, mut filter, owner, id)| {
            let runtime = runtime.clone();
            async move {
                let Some(page) = page else {
                    return Ok::<_, std::io::Error>(None);
                };
                let mut text = String::new();
                for event in &page.events {
                    let line = serde_json::to_string(event).map_err(std::io::Error::other)?;
                    text.push_str(&line);
                    text.push('\n');
                }
                let sent = sent + page.events.len() as u64;
                let next = match page.next_before {
                    Some(before) if sent < EXPORT_MAX_ROWS => {
                        filter.before = Some(before);
                        Some(
                            runtime
                                .netmon()
                                .network_event_page(&owner, &id, &filter)
                                .await
                                .map_err(std::io::Error::other)?,
                        )
                    }
                    _ => None,
                };
                Ok(Some((text, (next, sent, filter, owner, id))))
            }
        },
    );
    let mut response = Response::new(Body::from_stream(stream));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"network-{id}.jsonl\""))
            .map_err(anyhow::Error::from)?,
    );
    Ok(response)
}
