use crate::{
    App,
    error::Result,
    identity::{AdminIdentity, Identity},
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
    response::IntoResponse,
};
use firemage_wire::FileAssetTextUpdate;

// Any asset in the caller's library: its editable text or the reason it is not editable.
pub async fn read(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse> {
    let text = app.runtime.file_asset_text(&identity.user.id, &id).await?;
    Ok((
        [
            (header::ETAG, etag(&text.asset.sha256)),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Json(text),
    ))
}

// Saves edited text only while `If-Match` holds the asset's current sha256 (409 otherwise).
pub async fn write(
    AdminIdentity(identity): AdminIdentity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<FileAssetTextUpdate>,
) -> Result<impl IntoResponse> {
    let expected = crate::if_match::expected_revision(&headers, "asset's sha256")?
        .ok_or_else(|| anyhow::anyhow!("send the asset's sha256 in If-Match"))?;
    let asset = app
        .runtime
        .edit_file_asset_text(&identity.user.id, &id, &expected, input)
        .await?;
    app.record(&identity, "asset.replace", &id).await?;
    Ok(([(header::ETAG, etag(&asset.sha256))], Json(asset)))
}

fn etag(sha256: &str) -> String {
    format!("\"{sha256}\"")
}
