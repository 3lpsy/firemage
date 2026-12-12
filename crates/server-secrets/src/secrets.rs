use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Error, Identity, Result};
use firemage_wire::{PutSecret, SecretMetadata};

// An API token carries its administrator's identity, so sessions are not required here.

pub async fn list(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<Vec<SecretMetadata>>> {
    identity.ensure_admin()?;
    Ok(Json(
        runtime.secrets().await?.list(&identity.user.id).await?,
    ))
}
pub async fn put(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
    Json(input): Json<PutSecret>,
) -> Result<Json<SecretMetadata>> {
    identity.ensure_admin()?;
    let metadata = runtime
        .secrets()
        .await?
        .put_if_revision(&identity.user.id, &name, &input.value, input.revision)
        .await?;
    identity.record(&runtime, "secret.put", &name).await?;
    Ok(Json(metadata))
}
pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    if !runtime
        .secrets()
        .await?
        .delete(&identity.user.id, &name)
        .await?
    {
        return Err(Error(StatusCode::NOT_FOUND, "secret not found".into()));
    }
    identity.record(&runtime, "secret.delete", &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn source(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
    Json(input): Json<firemage_wire::SecretSourceUpdate>,
) -> Result<Json<SecretMetadata>> {
    identity.ensure_admin()?;
    let metadata = runtime
        .secrets()
        .await?
        .put_source(&identity.user.id, &name, &input)
        .await?;
    identity.record(&runtime, "secret.source", &name).await?;
    Ok(Json(metadata))
}

pub async fn check(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
) -> Result<Json<firemage_wire::SecretCheck>> {
    identity.ensure_admin()?;
    let result = runtime
        .secrets()
        .await?
        .check(&identity.user.id, &name)
        .await?;
    identity
        .record(
            &runtime,
            if result.status == firemage_wire::SecretCheckStatus::Available {
                "secret.check.available"
            } else {
                "secret.check.unavailable"
            },
            &name,
        )
        .await?;
    Ok(Json(result))
}

pub async fn refresh(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    runtime
        .secrets()
        .await?
        .refresh(&identity.user.id, &name)
        .await?;
    identity.record(&runtime, "secret.refresh", &name).await?;
    Ok(StatusCode::NO_CONTENT)
}
