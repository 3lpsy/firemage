use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::HardwareDiscovery;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {}

pub async fn start(
    identity: Identity,
    State(runtime): State<Runtime>,
    Json(_): Json<Start>,
) -> Result<Json<HardwareDiscovery>> {
    identity.ensure_admin()?;
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    let scan = runtime.hardware().start_hardware_discovery(&actor).await?;
    identity
        .record(&runtime, "hardware.discover", &scan.id.to_string())
        .await?;
    Ok(Json(scan))
}

pub async fn get(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<HardwareDiscovery>> {
    identity.ensure_admin()?;
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    Ok(Json(
        runtime.hardware().hardware_discovery(&actor, &id).await?,
    ))
}

pub async fn stop(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let actor = runtime.hardware().hardware_actor(&identity.user.id).await?;
    runtime
        .hardware()
        .stop_hardware_discovery(&actor, &id)
        .await?;
    identity
        .record(&runtime, "hardware.discovery-stop", &id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
