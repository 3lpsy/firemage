use super::payload::SensitiveJson;
use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::*;

pub async fn rotate(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityRotate>,
) -> Result<Json<ManagedIdentity>> {
    identity.ensure_admin()?;
    ensure_identity_id(&id)?;
    input.material.validate()?;
    let row = app
        .runtime
        .rotate_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.rotate", &id).await?;
    Ok(Json(row))
}

pub async fn certificate(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityCertificateUpdate>,
) -> Result<Json<ManagedIdentity>> {
    identity.ensure_admin()?;
    ensure_identity_id(&id)?;
    input.validate()?;
    let row = app
        .runtime
        .certify_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.certificate", &id).await?;
    Ok(Json(row))
}

pub async fn unlock(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityUnlock>,
) -> Result<StatusCode> {
    ensure_identity_id(&id)?;
    input.validate()?;
    app.runtime
        .unlock_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.unlock", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn lock(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityLock>,
) -> Result<StatusCode> {
    ensure_identity_id(&id)?;
    if input.vm_ids.is_empty() {
        identity.ensure_admin()?;
    }
    crate::ensure!(input.vm_ids.len() <= 128, "select at most 128 VMs to lock");
    for vm in &input.vm_ids {
        ensure_identity_id(vm)?;
    }
    app.runtime
        .lock_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.lock", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn check(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityCheck>,
) -> Result<Json<IdentityCheckResult>> {
    ensure_identity_id(&id)?;
    ensure_identity_id(&input.vm_id)?;
    ensure_identity_alias(&input.binding_alias)?;
    let result = app
        .runtime
        .check_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.check", &id).await?;
    Ok(Json(result))
}
