use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{AdminIdentity, Identity, Result};
use firemage_wire::{Kernel, KernelAlias, KernelImport};

pub async fn list(
    _identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<Vec<Kernel>>> {
    Ok(Json(runtime.kernels().await?))
}
pub async fn upload(
    AdminIdentity(identity): AdminIdentity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
    Query(alias): Query<KernelAlias>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Kernel>> {
    alias.validate()?;
    let body = firemage_server_extractors::upload_body::upload(
        &headers,
        body,
        firemage_wire::KERNEL_MAX_BYTES,
    )?;
    let kernel = runtime
        .upload_kernel(&name, alias.alias.as_deref().unwrap_or_default(), body)
        .await?;
    identity.record(&runtime, "kernel.upload", &name).await?;
    Ok(Json(kernel))
}
pub async fn import(
    identity: Identity,
    State(runtime): State<Runtime>,
    Json(input): Json<KernelImport>,
) -> Result<Json<Kernel>> {
    identity.ensure_admin()?;
    let kernel = runtime.import_kernel(&identity.user.id, &input).await?;
    identity
        .record(&runtime, "kernel.import", &input.name)
        .await?;
    Ok(Json(kernel))
}
pub async fn alias(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
    Json(input): Json<KernelAlias>,
) -> Result<Json<Kernel>> {
    identity.ensure_admin()?;
    let kernel = runtime.alias_kernel(&name, &input).await?;
    identity.record(&runtime, "kernel.alias", &name).await?;
    Ok(Json(kernel))
}
pub async fn delete(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    runtime.delete_kernel(&name).await?;
    identity.record(&runtime, "kernel.delete", &name).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn source(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<Option<firemage_wire::ResourceSourceView>>> {
    identity.ensure_admin()?;
    Ok(Json(
        runtime
            .resource_source_view(
                &identity.user.id,
                firemage_wire::ResourceSourceKind::Kernel,
                &id,
            )
            .await?,
    ))
}
