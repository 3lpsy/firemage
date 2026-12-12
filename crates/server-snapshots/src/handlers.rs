use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{Snapshot, SnapshotLimits, SnapshotRestore, SnapshotSave, SnapshotUpload, Vm};
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<Vec<Snapshot>>> {
    Ok(Json(if identity.user.admin {
        runtime.snapshots_all().await?
    } else {
        runtime.snapshots(&identity.user.id).await?
    }))
}

async fn owned_snapshot(runtime: &Runtime, identity: &Identity, id: &str) -> Result<Snapshot> {
    Ok(if identity.user.admin {
        runtime.snapshot_by_id(id).await?
    } else {
        runtime.snapshot(&identity.user.id, id).await?
    })
}
pub async fn limits(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<SnapshotLimits>> {
    identity.ensure_admin()?;
    Ok(Json(SnapshotLimits {
        max_bytes: runtime.config.snapshot_max_bytes(),
    }))
}
pub async fn upload(
    identity: Identity,
    State(runtime): State<Runtime>,
    Query(input): Query<SnapshotUpload>,
    body: Body,
) -> Result<Json<Snapshot>> {
    identity.ensure_admin()?;
    firemage_wire::ensure_alias("snapshot alias", &input.alias)?;
    let temporary = tempfile::Builder::new()
        .prefix("upload-")
        .tempfile_in(runtime.snapshot_directory()?)
        .map_err(anyhow::Error::from)?;
    let mut output = tokio::fs::File::from_std(temporary.reopen().map_err(anyhow::Error::from)?);
    let mut stream = body.into_data_stream();
    let limit = runtime.config.snapshot_max_bytes();
    let mut size = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(anyhow::Error::from)?;
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| firemage_errors::invalid!("snapshot size overflow"))?;
        if size > limit {
            return Err(firemage_server_extractors::Error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "snapshot exceeds configured upload limit".into(),
            ));
        }
        output
            .write_all(&chunk)
            .await
            .map_err(anyhow::Error::from)?;
    }
    output.sync_all().await.map_err(anyhow::Error::from)?;
    drop(output);
    let snapshot = runtime
        .import_snapshot(&identity.user.id, input, temporary.path())
        .await?;
    identity
        .record(&runtime, "snapshot.upload", &snapshot.id)
        .await?;
    Ok(Json(snapshot))
}
pub async fn download(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Response> {
    let snapshot = owned_snapshot(&runtime, &identity, &id).await?;
    let (file, snapshot) = runtime.snapshot_download(&snapshot.owner_id, &id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}.fmsnap\"", snapshot.id),
            ),
            (header::CONTENT_LENGTH, snapshot.size_bytes.to_string()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(file)),
    )
        .into_response())
}
pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let snapshot = owned_snapshot(&runtime, &identity, &id).await?;
    runtime.delete_snapshot(&snapshot.owner_id, &id).await?;
    identity.record(&runtime, "snapshot.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn trust(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<Snapshot>> {
    identity.ensure_admin()?;
    let snapshot = owned_snapshot(&runtime, &identity, &id).await?;
    let snapshot = runtime.trust_snapshot(&snapshot.owner_id, &id).await?;
    identity.record(&runtime, "snapshot.trust", &id).await?;
    Ok(Json(snapshot))
}
pub async fn save(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<SnapshotSave>,
) -> Result<Json<Snapshot>> {
    identity.ensure_admin()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let snapshot = runtime.save_snapshot(&owner, &id, &input.alias).await?;
    identity
        .record(&runtime, "snapshot.save", &snapshot.id)
        .await?;
    Ok(Json(snapshot))
}
pub async fn restore(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(input): Json<SnapshotRestore>,
) -> Result<Json<Vm>> {
    identity.ensure_admin()?;
    let snapshot = owned_snapshot(&runtime, &identity, &input.snapshot_id).await?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let vm = runtime
        .restore_snapshot_from(&owner, &id, &snapshot.owner_id, &input.snapshot_id)
        .await?;
    identity.record(&runtime, "snapshot.restore", &id).await?;
    Ok(Json(vm))
}
