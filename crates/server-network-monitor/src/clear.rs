use axum::{
    Json,
    extract::{Path, State},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{NetworkClear, NetworkClearResult};
use serde_json::{Value, json};

/// Administrator clear of one run or a VM's history; 409 while that scope is being captured.
/// Recorded in activity like every other mutation.
pub async fn clear(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Json(request): Json<NetworkClear>,
) -> Result<Json<NetworkClearResult>> {
    identity.ensure_admin()?;
    request.validate()?;
    let owner = firemage_server_extractors::owned_vm(&runtime, &identity, &id)
        .await?
        .owner_id;
    let result = runtime
        .netmon()
        .clear_network(&owner, &id, request.run.as_deref())
        .await?;
    identity.record(&runtime, "network.clear", &id).await?;
    Ok(Json(result))
}

/// Administrator clear of all history and pcaps; 409 while any capture remains.
pub async fn clear_all(identity: Identity, State(runtime): State<Runtime>) -> Result<Json<Value>> {
    identity.ensure_admin()?;
    let deleted = runtime.netmon().clear_all_network_events().await?;
    identity.record(&runtime, "network.clear", "server").await?;
    Ok(Json(json!({"deleted": deleted})))
}
