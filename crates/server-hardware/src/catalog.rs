use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{HardwareDevice, HardwareEnroll, HardwareInventory, HardwareRename};

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<HardwareInventory>> {
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(runtime.hardware().hardware_inventory(&actor).await?))
}

pub async fn get(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<HardwareDevice>> {
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(runtime.hardware().hardware_device(&actor, &id).await?))
}

pub async fn enroll(
    identity: Identity,
    State(runtime): State<Runtime>,
    Json(input): Json<HardwareEnroll>,
) -> Result<Json<HardwareDevice>> {
    identity.ensure_admin()?;
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    let device = runtime.hardware().enroll_hardware(&actor, input).await?;
    identity
        .record(&runtime, "hardware.enroll", &device.id.to_string())
        .await?;
    Ok(Json(device))
}

pub async fn rename(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<HardwareRename>,
) -> Result<Json<HardwareDevice>> {
    identity.ensure_admin()?;
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    let device = runtime
        .hardware()
        .rename_hardware(&actor, &id, input)
        .await?;
    identity.record(&runtime, "hardware.rename", &id).await?;
    Ok(Json(device))
}

#[derive(serde::Deserialize)]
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
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    runtime
        .hardware()
        .delete_hardware(&actor, &id, input.revision)
        .await?;
    identity.record(&runtime, "hardware.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
