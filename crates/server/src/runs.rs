use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{Run, RunDelete, RunList, ensure_asset_id};
use serde_json::{Value, json};

/// Optional `run` query parameter of the log and file routes, validated before any lookup.
pub fn run_param(run: &Option<String>) -> anyhow::Result<Option<&str>> {
    if let Some(run) = run {
        ensure_asset_id(run)?;
    }
    Ok(run.as_deref())
}

pub async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<RunList>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(app.runtime.runs(&owner, &id).await?))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path((id, run)): Path<(String, String)>,
) -> Result<Json<Run>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(app.runtime.run(&owner, &id, &run).await?))
}

pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path((id, run)): Path<(String, String)>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    app.runtime.delete_runs(&owner, &id, &[run]).await?;
    app.record(&identity, "vm.run.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Bulk delete; every id is validated before anything is removed, so a retry is idempotent.
pub async fn delete_many(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(request): Json<RunDelete>,
) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    let deleted = app.runtime.delete_runs(&owner, &id, &request.ids).await?;
    app.record(&identity, "vm.run.delete", &id).await?;
    Ok(Json(json!({"deleted": deleted})))
}
