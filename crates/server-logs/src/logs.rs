use axum::{
    Json,
    extract::{Path, Query, State},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{LogPage, LogStream};
use serde::Deserialize;

/// `segment` N reads the rotated `<stream>.N`; 0 or absent reads the live file.
#[derive(Default, Deserialize)]
pub struct LogQuery {
    stream: Option<LogStream>,
    offset: Option<u64>,
    run: Option<String>,
    segment: Option<u64>,
}

pub async fn read(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Json<LogPage>> {
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        runtime
            .read_log(
                &owner,
                &id,
                firemage_server_extractors::run_param(&query.run)?,
                query.stream,
                query.offset,
                query.segment,
            )
            .await?,
    ))
}
