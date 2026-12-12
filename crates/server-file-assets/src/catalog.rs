use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{AdminIdentity, Identity, Result};
use firemage_wire::{
    FileAsset, FileAssetAlias, FileAssetImport, FileAssetLimits, FileAssetReplace, FileAssetUpload,
};

pub async fn limits(_identity: Identity, State(runtime): State<Runtime>) -> Json<FileAssetLimits> {
    Json(FileAssetLimits {
        max_bytes: runtime.config.asset_max_bytes(),
    })
}

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<Vec<FileAsset>>> {
    Ok(Json(
        runtime
            .assets()
            .refresh_file_assets(&identity.user.id)
            .await?,
    ))
}
pub async fn import(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Json(input): Json<FileAssetImport>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .import_file_asset(&identity.user.id, input)
        .await?;
    identity.record(&runtime, "asset.import", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn upload(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Query(input): Query<FileAssetUpload>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<FileAsset>> {
    let body = firemage_server_extractors::upload_body::upload(
        &headers,
        body,
        runtime.config.asset_max_bytes(),
    )?;
    let asset = runtime
        .assets()
        .upload_file_asset(&identity.user.id, input, body)
        .await?;
    identity.record(&runtime, "asset.upload", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn alias(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<FileAssetAlias>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .alias_file_asset(&identity.user.id, &id, &input.alias)
        .await?;
    identity.record(&runtime, "asset.alias", &id).await?;
    Ok(Json(asset))
}
// Replaces bytes in place; the asset keeps its ID and alias and VMs pick it up on their next start.
pub async fn replace(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(input): Query<FileAssetReplace>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<FileAsset>> {
    let body = firemage_server_extractors::upload_body::upload(
        &headers,
        body,
        runtime.config.asset_max_bytes(),
    )?;
    let asset = runtime
        .assets()
        .replace_file_asset(&identity.user.id, &id, input, body)
        .await?;
    identity.record(&runtime, "asset.replace", &id).await?;
    Ok(Json(asset))
}
// Import-over requires the same alias. A matching SHA skips the download only when
// source, authentication, route and filename also match; otherwise it replaces the bytes.
pub async fn import_over(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<FileAssetImport>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .replace_file_asset_from_url(&identity.user.id, &id, input)
        .await?;
    identity.record(&runtime, "asset.replace", &id).await?;
    Ok(Json(asset))
}
pub async fn delete(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    runtime
        .assets()
        .delete_file_asset(&identity.user.id, &id)
        .await?;
    identity.record(&runtime, "asset.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
// Downloads as an attachment named like the asset; the ETag is the sha256 of these bytes.
// The body streams, and a file that no longer matches its row aborts it before the end.
pub async fn content(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse> {
    let download = runtime
        .assets()
        .file_asset_download(&identity.user.id, &id)
        .await?;
    let disposition = firemage_server_extractors::disposition::attachment(&download.filename, &id)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, download.size_bytes.to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::ETAG, format!("\"{}\"", download.sha256)),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(download.content)),
    ))
}

pub async fn source(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<Option<firemage_wire::ResourceSourceView>>> {
    Ok(Json(
        runtime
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
    State(runtime): State<Runtime>,
    Json(input): Json<firemage_wire::FileAssetGitImport>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .import_git_asset(&identity.user.id, input)
        .await?;
    identity.record(&runtime, "asset.import", &asset.id).await?;
    Ok(Json(asset))
}
pub async fn refresh(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .refresh_file_asset(&identity.user.id, &id)
        .await?;
    identity.record(&runtime, "asset.refresh", &id).await?;
    Ok(Json(asset))
}
pub async fn update_source(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<firemage_wire::FileAssetSourceUpdate>,
) -> Result<Json<FileAsset>> {
    let asset = runtime
        .assets()
        .update_file_asset_source(&identity.user.id, &id, input)
        .await?;
    identity.record(&runtime, "asset.replace", &id).await?;
    Ok(Json(asset))
}
