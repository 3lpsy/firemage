use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::VolumeView;

/// Declared volumes with their host disks; owners and administrators may read them.
pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<Vec<VolumeView>>> {
    let row = firemage_server_extractors::owned_vm(&runtime, &identity, &id).await?;
    Ok(Json(runtime.volumes(&row.owner_id, &row.id).await?))
}

/// Deletes a stopped VM's volume disk; its next start recreates the volume empty.
pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path((id, name)): Path<(String, String)>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    firemage_wire::ensure_volume_name(&name)?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    runtime.delete_volume(&owner, &id, &name).await?;
    identity.record(&runtime, "vm.volume.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
