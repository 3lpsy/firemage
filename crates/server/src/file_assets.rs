use crate::{
    App,
    error::Result,
    identity::{AdminIdentity, Identity},
};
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
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Json(input): Json<FileAssetImport>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .import_file_asset(&identity.user.id, input)
        .await?;
    app.record(&identity, "asset.import", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn upload(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Query(input): Query<FileAssetUpload>,
    body: Bytes,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .upload_file_asset(&identity.user.id, input, body)
        .await?;
    app.record(&identity, "asset.upload", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn alias(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<FileAssetAlias>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .alias_file_asset(&identity.user.id, &id, &input.alias)
        .await?;
    app.record(&identity, "asset.alias", &id).await?;
    Ok(Json(asset))
}
// Replaces bytes in place; the asset keeps its ID and alias and VMs pick it up on their next start.
pub async fn replace(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(input): Query<FileAssetReplace>,
    body: Bytes,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .replace_file_asset(&identity.user.id, &id, input, body)
        .await?;
    app.record(&identity, "asset.replace", &id).await?;
    Ok(Json(asset))
}
// Import-over requires the same alias. A matching SHA skips the download only when
// source, authentication, route and filename also match; otherwise it replaces the bytes.
pub async fn import_over(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<FileAssetImport>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .replace_file_asset_from_url(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "asset.replace", &id).await?;
    Ok(Json(asset))
}
pub async fn delete(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    app.runtime
        .delete_file_asset(&identity.user.id, &id)
        .await?;
    app.record(&identity, "asset.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
// Downloads as an attachment named like the asset; the ETag is the sha256 of these bytes.
pub async fn content(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse> {
    let download = app
        .runtime
        .file_asset_download(&identity.user.id, &id)
        .await?;
    let disposition = crate::disposition::attachment(&download.filename, &id)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::ETAG, format!("\"{}\"", download.sha256)),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        download.bytes,
    ))
}

pub async fn source(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Option<firemage_wire::ResourceSourceView>>> {
    Ok(Json(
        app.runtime
            .resource_source_view(
                &identity.user.id,
                firemage_wire::ResourceSourceKind::FileAsset,
                &id,
            )
            .await?,
    ))
}

pub async fn git(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Json(input): Json<firemage_wire::FileAssetGitImport>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .import_git_asset(&identity.user.id, input)
        .await?;
    app.record(&identity, "asset.import", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn refresh(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .refresh_file_asset(&identity.user.id, &id)
        .await?;
    app.record(&identity, "asset.refresh", &id).await?;
    Ok(Json(asset))
}
pub async fn update_source(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<firemage_wire::FileAssetSourceUpdate>,
) -> Result<Json<FileAsset>> {
    let asset = app
        .runtime
        .update_file_asset_source(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "asset.replace", &id).await?;
    Ok(Json(asset))
}
