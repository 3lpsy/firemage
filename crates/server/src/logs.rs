use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use firemage_wire::{LogPage, LogStream};
use serde::Deserialize;

#[derive(Default, Deserialize)]
pub struct LogQuery {
    stream: Option<LogStream>,
    offset: Option<u64>,
    run: Option<String>,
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
            )
            .await?,
    ))
}
