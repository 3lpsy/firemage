use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::HardwareDiscovery;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {}

pub async fn start(
    identity: Identity,
    State(app): State<App>,
    Json(_): Json<Start>,
) -> Result<Json<HardwareDiscovery>> {
    identity.ensure_admin()?;
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    let scan = app.runtime.start_hardware_discovery(&actor).await?;
    app.record(&identity, "hardware.discover", &scan.id.to_string())
        .await?;
    Ok(Json(scan))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<HardwareDiscovery>> {
    identity.ensure_admin()?;
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    Ok(Json(app.runtime.hardware_discovery(&actor, &id).await?))
}

pub async fn stop(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let actor = app.runtime.hardware_actor(&identity.user.id).await?;
    app.runtime.stop_hardware_discovery(&actor, &id).await?;
    app.record(&identity, "hardware.discovery-stop", &id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
