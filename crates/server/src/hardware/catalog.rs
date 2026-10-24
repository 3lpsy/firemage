use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use firemage_wire::{HardwareDevice, HardwareEnroll, HardwareInventory, HardwareRename};

pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<HardwareInventory>> {
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.hardware_inventory(&actor).await?))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<HardwareDevice>> {
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.hardware_device(&actor, &id).await?))
}

pub async fn enroll(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<HardwareEnroll>,
) -> Result<Json<HardwareDevice>> {
    identity.ensure_admin()?;
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    let device = app.runtime.enroll_hardware(&actor, input).await?;
    app.record(&identity, "hardware.enroll", &device.id.to_string())
        .await?;
    Ok(Json(device))
}

pub async fn rename(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<HardwareRename>,
) -> Result<Json<HardwareDevice>> {
    identity.ensure_admin()?;
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    let device = app.runtime.rename_hardware(&actor, &id, input).await?;
    app.record(&identity, "hardware.rename", &id).await?;
    Ok(Json(device))
}

#[derive(serde::Deserialize)]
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
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    app.runtime
        .delete_hardware(&actor, &id, input.revision)
        .await?;
    app.record(&identity, "hardware.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
