use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};

pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        serde_json::to_value(app.runtime.vm_mount_status(&owner, &id).await?)
            .map_err(anyhow::Error::from)?,
    ))
}

pub async fn diagnostics(
    identity: Identity,
    State(app): State<App>,
    Path((id, mount)): Path<(String, String)>,
) -> Result<Json<firemage_mount_types::MountDiagnostics>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        app.runtime
            .vm_mount_diagnostics(&owner, &id, &mount)
            .await?,
    ))
}

pub async fn retry(
    identity: Identity,
    State(app): State<App>,
    Path((id, mount)): Path<(String, String)>,
    Json(input): Json<firemage_wire::MountRetryRequest>,
) -> Result<(
    axum::http::StatusCode,
    Json<firemage_wire::MountRetryOperation>,
)> {
    identity.ensure_admin()?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    let operation = app.runtime.retry_mount(&owner, &id, &mount, input).await?;
    app.record(&identity, "vm.mount.retry", &id).await?;
    Ok((axum::http::StatusCode::ACCEPTED, Json(operation)))
}

pub async fn all_diagnostics(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vec<firemage_mount_types::MountDiagnostics>>> {
    let vm = crate::resources::owned_vm(&app, &identity, &id).await?;
    let spec: firemage_wire::VmSpec =
        serde_json::from_str(&vm.spec).map_err(anyhow::Error::from)?;
    let mut results = Vec::new();
    for attachment in &spec.mounts {
        results.push(
            app.runtime
                .vm_mount_diagnostics(&vm.owner_id, &id, &attachment.mount_id)
                .await?,
        );
    }
    Ok(Json(results))
}
