use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{CatalogMount, MountAttachments, MountDefinition, MountGrant, MountUpdate, Vm};

pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<Vec<CatalogMount>>> {
    Ok(Json(app.runtime.catalog_mounts(&identity.user.id).await?))
}
pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<CatalogMount>> {
    Ok(Json(
        app.runtime.catalog_mount(&identity.user.id, &id).await?,
    ))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<MountDefinition>,
) -> Result<Json<CatalogMount>> {
    identity.ensure_admin()?;
    let row = app.runtime.create_mount(&identity.user.id, input).await?;
    app.record(&identity, "mount.create", &row.id).await?;
    Ok(Json(app.runtime.mount_view(&identity.user.id, row).await?))
}
pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<MountUpdate>,
) -> Result<Json<CatalogMount>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .update_mount(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "mount.update", &id).await?;
    Ok(Json(app.runtime.mount_view(&identity.user.id, row).await?))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime.delete_mount(&identity.user.id, &id).await?;
    app.record(&identity, "mount.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn grant(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<MountGrant>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime
        .grant_mount(&identity.user.id, &id, &input)
        .await?;
    app.record(&identity, "mount.grant", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn revoke(
    identity: Identity,
    State(app): State<App>,
    Path((id, user)): Path<(String, String)>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime
        .revoke_mount(&identity.user.id, &id, &user)
        .await?;
    app.record(&identity, "mount.revoke", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn assign(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<MountAttachments>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let vm = app.runtime.assign_mounts(&row.owner_id, &id, input).await?;
    app.record(&identity, "vm.mounts", &id).await?;
    Ok(Json(vm))
}
