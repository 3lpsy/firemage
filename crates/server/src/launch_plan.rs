use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_wire::LaunchPlan;

/// Resolved Firecracker configuration for the owner or an administrator; read-only.
pub async fn read(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<LaunchPlan>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(app.runtime.launch_plan(&row.owner_id, &id).await?))
}
