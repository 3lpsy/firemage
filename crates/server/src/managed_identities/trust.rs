use super::payload::SensitiveJson;
use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::*;

pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<Vec<ServerTrust>>> {
    Ok(Json(app.runtime.server_trusts(&identity.user.id).await?))
}

pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<ServerTrust>> {
    ensure_identity_id(&id)?;
    Ok(Json(
        app.runtime.server_trust(&identity.user.id, &id).await?,
    ))
}

pub async fn create(
    identity: Identity,
    State(app): State<App>,
    SensitiveJson(input): SensitiveJson<TrustInput>,
) -> Result<Json<ServerTrust>> {
    identity.ensure_admin()?;
    input.validate()?;
    let row = app
        .runtime
        .create_server_trust(&identity.user.id, input)
        .await?;
    app.record(&identity, "identity.trust.create", &row.id)
        .await?;
    Ok(Json(row))
}

pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    SensitiveJson(input): SensitiveJson<TrustUpdate>,
) -> Result<Json<ServerTrust>> {
    identity.ensure_admin()?;
    ensure_identity_id(&id)?;
    input.input.validate()?;
    let row = app
        .runtime
        .update_server_trust(&identity.user.id, &id, input)
        .await?;
    app.record(&identity, "identity.trust.update", &id).await?;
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
        .delete_server_trust(&identity.user.id, &id)
        .await?;
    app.record(&identity, "identity.trust.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
