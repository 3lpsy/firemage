use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{Run, RunDelete, RunList};
use serde_json::{Value, json};

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<RunList>> {
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(runtime.runs(&owner, &id).await?))
}

pub async fn get(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path((id, run)): Path<(String, String)>,
) -> Result<Json<Run>> {
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(runtime.run(&owner, &id, &run).await?))
}

pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path((id, run)): Path<(String, String)>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    runtime.delete_runs(&owner, &id, &[run]).await?;
    identity.record(&runtime, "vm.run.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Bulk delete; every id is validated before anything is removed, so a retry is idempotent.
pub async fn delete_many(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(request): Json<RunDelete>,
) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let deleted = runtime.delete_runs(&owner, &id, &request.ids).await?;
    identity.record(&runtime, "vm.run.delete", &id).await?;
    Ok(Json(json!({"deleted": deleted})))
}
