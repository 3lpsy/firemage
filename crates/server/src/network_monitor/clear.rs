use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_wire::{NetworkClear, NetworkClearResult};
use serde_json::{Value, json};

/// Administrator clear of one run or a VM's history; 409 while that scope is being captured.
/// Recorded in activity like every other mutation.
pub async fn clear(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(request): Json<NetworkClear>,
) -> Result<Json<NetworkClearResult>> {
    identity.ensure_admin()?;
    request.validate()?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    let result = app
        .runtime
        .clear_network(&owner, &id, request.run.as_deref())
        .await?;
    app.record(&identity, "network.clear", &id).await?;
    Ok(Json(result))
}

/// Administrator clear of all history and pcaps; 409 while any capture remains.
pub async fn clear_all(identity: Identity, State(app): State<App>) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let deleted = app.runtime.clear_all_network_events().await?;
    app.record(&identity, "network.clear", "server").await?;
    Ok(Json(json!({"deleted": deleted})))
}
