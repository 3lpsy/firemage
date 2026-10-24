use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{CredentialProvider, CredentialProviderInput, CredentialProviderUpdate};

pub async fn list(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<CredentialProvider>>> {
    identity.ensure_admin()?;
    Ok(Json(
        app.runtime
            .catalog_credential_providers(&identity.user.id)
            .await?,
    ))
}
pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<CredentialProvider>> {
    identity.ensure_admin()?;
    Ok(Json(
        app.runtime
            .catalog_credential_provider(&identity.user.id, &id)
            .await?,
    ))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<CredentialProviderInput>,
) -> Result<Json<CredentialProvider>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .create_credential_provider(&identity.user.id, input)
        .await?;
    app.record(&identity, "credential-provider.create", &row.id)
        .await?;
    Ok(Json(row))
}
pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<CredentialProviderUpdate>,
) -> Result<Json<CredentialProvider>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .update_credential_provider(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "credential-provider.update", &id)
        .await?;
    Ok(Json(row))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    app.runtime
        .delete_credential_provider(&identity.user.id, &id)
        .await?;
    app.record(&identity, "credential-provider.delete", &id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
