use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
    response::IntoResponse,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{AdminIdentity, Identity, Result};
use firemage_wire::FileAssetTextUpdate;

// Any asset in the caller's library: its editable text or the reason it is not editable.
pub async fn read_text(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse> {
    let text = runtime
        .assets()
        .file_asset_text(&identity.user.id, &id)
        .await?;
    Ok((
        [
            (header::ETAG, etag(&text.asset.sha256)),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Json(text),
    ))
}

// Saves edited text only while `If-Match` holds the asset's current sha256 (409 otherwise).
pub async fn write_text(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<FileAssetTextUpdate>,
) -> Result<impl IntoResponse> {
    let expected =
        firemage_server_extractors::if_match::expected_revision(&headers, "asset's sha256")?
            .ok_or_else(|| firemage_errors::invalid!("send the asset's sha256 in If-Match"))?;
    let asset = runtime
        .assets()
        .edit_file_asset_text(&identity.user.id, &id, &expected, input)
        .await?;
    identity.record(&runtime, "asset.replace", &id).await?;
    Ok(([(header::ETAG, etag(&asset.sha256))], Json(asset)))
}

fn etag(sha256: &str) -> String {
    format!("\"{sha256}\"")
}
