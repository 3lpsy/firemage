use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{
    CatalogServiceMap, ServiceAttachments, ServiceMapCreate, ServiceMapStatus, ServiceMapUpdate, Vm,
};
use serde::Deserialize;

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<Vec<CatalogServiceMap>>> {
    Ok(Json(runtime.service_maps(&identity.user.id).await?))
}

pub async fn get(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<CatalogServiceMap>> {
    Ok(Json(runtime.service_map(&identity.user.id, &id).await?))
}

pub async fn create(
    identity: Identity,
    State(runtime): State<Runtime>,
    Json(input): Json<ServiceMapCreate>,
) -> Result<Json<CatalogServiceMap>> {
    identity.ensure_admin()?;
    let map = runtime.create_service_map(&identity.user.id, input).await?;
    identity
        .record(&runtime, "service-map.create", &map.id)
        .await?;
    Ok(Json(map))
}

pub async fn update(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<ServiceMapUpdate>,
) -> Result<Json<CatalogServiceMap>> {
    identity.ensure_admin()?;
    let map = runtime
        .update_service_map(&identity.user.id, &id, input)
        .await?;
    identity.record(&runtime, "service-map.update", &id).await?;
    Ok(Json(map))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    revision: u64,
}

pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(input): Query<Revision>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    runtime
        .delete_service_map(&identity.user.id, &id, input.revision)
        .await?;
    identity.record(&runtime, "service-map.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn status(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<ServiceMapStatus>> {
    Ok(Json(
        runtime.service_map_status(&identity.user.id, &id).await?,
    ))
}

pub async fn assign(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<ServiceAttachments>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let vm = firemage_server_extractors::owned_vm(&runtime, &identity, &id).await?;
    let result = runtime.assign_services(&vm.owner_id, &id, input).await?;
    identity.record(&runtime, "vm.services", &id).await?;
    Ok(Json(result))
}
