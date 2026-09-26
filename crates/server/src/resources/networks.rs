use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{Network, NetworkSpec};
pub async fn list_networks(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<Network>>> {
    Ok(Json(app.runtime.networks(identity.owner_scope()).await?))
}
pub async fn get_network(
    identity: Identity,
    State(app): State<App>,
    Path(name): Path<String>,
) -> Result<Json<Network>> {
    Ok(Json(
        app.runtime.network(identity.owner_scope(), &name).await?,
    ))
}
pub async fn create_network(
    identity: Identity,
    State(app): State<App>,
    Json(spec): Json<NetworkSpec>,
) -> Result<Json<Network>> {
    identity.ensure_admin()?;
    let network = app.runtime.create_network(&identity.user.id, spec).await?;
    app.record(&identity, "network.create", &network.spec.name)
        .await?;
    Ok(Json(network))
}
pub async fn delete_network(
    identity: Identity,
    State(app): State<App>,
    Path(name): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .network_row(identity.owner_scope(), &name)
        .await?;
    app.runtime.delete_network(&row.owner_id, &row.id).await?;
    app.record(&identity, "network.delete", &name).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn update_network(
    identity: Identity,
    State(app): State<App>,
    Path(name): Path<String>,
    Json(spec): Json<NetworkSpec>,
) -> Result<Json<Network>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .network_row(identity.owner_scope(), &name)
        .await?;
    let network = app
        .runtime
        .update_network(&row.owner_id, &row.id, spec)
        .await?;
    app.record(&identity, "network.update", &name).await?;
    Ok(Json(network))
}
