use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::VolumeView;

/// Declared volumes with their host disks; owners and administrators may read them.
pub async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vec<VolumeView>>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(app.runtime.volumes(&row.owner_id, &row.id).await?))
}

/// Deletes a stopped VM's volume disk; its next start recreates the volume empty.
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path((id, name)): Path<(String, String)>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    firemage_wire::ensure_volume_name(&name)?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    app.runtime.delete_volume(&owner, &id, &name).await?;
    app.record(&identity, "vm.volume.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
