use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::GuestDirectory;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryQuery {
    #[serde(default = "root_inode")]
    inode: u32,
    run: Option<String>,
}
fn root_inode() -> u32 {
    firemage_wire::GUEST_ROOT_INODE
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadQuery {
    inode: u32,
    #[serde(default)]
    filename: String,
    run: Option<String>,
}

pub async fn directory(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<DirectoryQuery>,
) -> Result<Json<GuestDirectory>> {
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(
        runtime
            .guest_directory(
                &owner,
                &id,
                query.inode,
                firemage_server_extractors::run_param(&query.run)?,
            )
            .await?,
    ))
}

pub async fn download(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Result<Response> {
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let disposition = firemage_server_extractors::disposition::attachment(
        &query.filename,
        &format!("inode-{}", query.inode),
    )?;
    let (file, size) = runtime
        .guest_download(
            &owner,
            &id,
            query.inode,
            firemage_server_extractors::run_param(&query.run)?,
        )
        .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(file)),
    )
        .into_response())
}
