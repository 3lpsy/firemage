use super::payload::SensitiveJson;
use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::*;

pub async fn list(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<ManagedIdentity>>> {
    Ok(Json(
        app.runtime.managed_identities(&identity.user.id).await?,
    ))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<ManagedIdentity>> {
    ensure_identity_id(&id)?;
    Ok(Json(
        app.runtime.managed_identity(&identity.user.id, &id).await?,
    ))
}

pub async fn import(
    identity: Identity,
    State(app): State<App>,
    SensitiveJson(input): SensitiveJson<IdentityImport>,
) -> Result<Json<ManagedIdentity>> {
    identity.ensure_admin()?;
    input.validate()?;
    let row = app
        .runtime
        .import_managed_identity(&identity.user.id, input)
        .await?;
    app.record(&identity, "identity.import", &row.id).await?;
    Ok(Json(row))
}

pub async fn validate(
    identity: Identity,
    State(app): State<App>,
    SensitiveJson(input): SensitiveJson<IdentityImport>,
) -> Result<Json<IdentityImportPreview>> {
    identity.ensure_admin()?;
    input.validate()?;
    Ok(Json(
        app.runtime
            .validate_managed_identity(&identity.user.id, input)
            .await?,
    ))
}

pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<IdentityUpdate>,
) -> Result<Json<ManagedIdentity>> {
    identity.ensure_admin()?;
    ensure_identity_id(&id)?;
    ensure_identity_alias(&input.alias)?;
    ensure_identity_text(&input.description, 2048, "description")?;
    let row = app
        .runtime
        .update_managed_identity(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.update", &id).await?;
    Ok(Json(row))
}

pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    ensure_identity_id(&id)?;
    app.runtime
        .delete_managed_identity(&identity.user.id, &id)
        .await?;
    app.record(&identity, "identity.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn usage(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vec<IdentityUsage>>> {
    ensure_identity_id(&id)?;
    Ok(Json(
        app.runtime
            .managed_identity_usage(&identity.user.id, &id)
            .await?,
    ))
}

pub async fn asset_usage(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vec<String>>> {
    ensure_asset_id(&id)?;
    Ok(Json(
        firemage_queries::identity_asset_referrers(&app.runtime.db, &identity.user.id, &id).await?,
    ))
}
