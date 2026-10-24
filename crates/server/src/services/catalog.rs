use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use firemage_wire::{
    CatalogServiceMap, ServiceAttachments, ServiceMapCreate, ServiceMapStatus, ServiceMapUpdate, Vm,
};
use serde::Deserialize;

pub async fn list(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<CatalogServiceMap>>> {
    Ok(Json(app.runtime.service_maps(&identity.user.id).await?))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<CatalogServiceMap>> {
    Ok(Json(app.runtime.service_map(&identity.user.id, &id).await?))
}

pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<ServiceMapCreate>,
) -> Result<Json<CatalogServiceMap>> {
    identity.ensure_admin()?;
    let map = app
        .runtime
        .create_service_map(&identity.user.id, input)
        .await?;
    app.record(&identity, "service-map.create", &map.id).await?;
    Ok(Json(map))
}

pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<ServiceMapUpdate>,
) -> Result<Json<CatalogServiceMap>> {
    identity.ensure_admin()?;
    let map = app
        .runtime
        .update_service_map(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "service-map.update", &id).await?;
    Ok(Json(map))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    revision: u64,
}

pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(input): Query<Revision>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime
        .delete_service_map(&identity.user.id, &id, input.revision)
        .await?;
    app.record(&identity, "service-map.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<ServiceMapStatus>> {
    Ok(Json(
        app.runtime
            .service_map_status(&identity.user.id, &id)
            .await?,
    ))
}

pub async fn assign(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<ServiceAttachments>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let vm = crate::resources::owned_vm(&app, &identity, &id).await?;
    let result = app
        .runtime
        .assign_services(&vm.owner_id, &id, input)
        .await?;
    app.record(&identity, "vm.services", &id).await?;
    Ok(Json(result))
}
