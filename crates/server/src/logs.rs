use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
};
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
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<LogQuery>,
) -> Result<Json<LogPage>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        app.runtime
            .read_log(
                &owner,
                &id,
                crate::runs::run_param(&query.run)?,
                query.stream,
                query.offset,
                query.segment,
            )
            .await?,
    ))
}
