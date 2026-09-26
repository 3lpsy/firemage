use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use firemage_wire::{
    FileAsset, FileAssetAlias, FileAssetImport, FileAssetLimits, FileAssetReplace, FileAssetUpload,
};

pub async fn limits(_identity: Identity, State(app): State<App>) -> Json<FileAssetLimits> {
    Json(FileAssetLimits {
        max_bytes: app.runtime.config.asset_max_bytes(),
    })
}

pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<Vec<FileAsset>>> {
    Ok(Json(
        app.runtime.refresh_file_assets(&identity.user.id).await?,
    ))
}
pub async fn import(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<FileAssetImport>,
) -> Result<Json<FileAsset>> {
    identity.ensure_admin()?;
    let asset = app
        .runtime
        .import_file_asset(&identity.user.id, input)
        .await?;
    app.record(&identity, "asset.import", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn upload(
    identity: Identity,
    State(app): State<App>,
    Query(input): Query<FileAssetUpload>,
    body: Bytes,
) -> Result<Json<FileAsset>> {
    identity.ensure_admin()?;
    let asset = app
        .runtime
        .upload_file_asset(&identity.user.id, input, body)
        .await?;
    app.record(&identity, "asset.upload", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn alias(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<FileAssetAlias>,
) -> Result<Json<FileAsset>> {
    identity.ensure_admin()?;
    let asset = app
        .runtime
        .alias_file_asset(&identity.user.id, &id, &input.alias)
        .await?;
    app.record(&identity, "asset.alias", &id).await?;
    Ok(Json(asset))
}
// Replaces bytes in place; the asset keeps its ID and alias and VMs pick it up on their next start.
pub async fn replace(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(input): Query<FileAssetReplace>,
    body: Bytes,
) -> Result<Json<FileAsset>> {
    identity.ensure_admin()?;
    let asset = app
        .runtime
        .replace_file_asset(&identity.user.id, &id, input, body)
        .await?;
    app.record(&identity, "asset.replace", &id).await?;
    Ok(Json(asset))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime
        .delete_file_asset(&identity.user.id, &id)
        .await?;
    app.record(&identity, "asset.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn content(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse> {
    let bytes = app
        .runtime
        .file_asset_content(&identity.user.id, &id)
        .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    ))
}
