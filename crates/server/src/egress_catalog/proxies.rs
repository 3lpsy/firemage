use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{CatalogUpstreamProxy, UpstreamProxyInput, UpstreamProxyUpdate};

pub async fn list(
    identity: Identity,
    State(app): State<App>,
) -> Result<Json<Vec<CatalogUpstreamProxy>>> {
    Ok(Json(
        app.runtime.catalog_proxies(identity.owner_scope()).await?,
    ))
}
pub async fn get(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<CatalogUpstreamProxy>> {
    Ok(Json(
        app.runtime
            .catalog_proxy(identity.owner_scope(), &id)
            .await?,
    ))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<UpstreamProxyInput>,
) -> Result<Json<CatalogUpstreamProxy>> {
    identity.ensure_admin()?;
    let row = app
        .runtime
        .create_upstream_proxy(&identity.user.id, input)
        .await?;
    app.record(&identity, "egress.proxy.create", &row.id)
        .await?;
    Ok(Json(app.runtime.proxy_view(row).await?))
}
pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<UpstreamProxyUpdate>,
) -> Result<Json<CatalogUpstreamProxy>> {
    identity.ensure_admin()?;
    let row = app.runtime.proxy_row(identity.owner_scope(), &id).await?;
    let row = app
        .runtime
        .update_upstream_proxy(&row.owner_id, &id, input)
        .await?;
    app.record(&identity, "egress.proxy.update", &id).await?;
    Ok(Json(app.runtime.proxy_view(row).await?))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let row = app.runtime.proxy_row(identity.owner_scope(), &id).await?;
    let _configuration = app.runtime.lock("server-config").await;
    app.management
        .view()?
        .server_draft()?
        .ensure_outbound_proxy_unreferenced(&row.owner_id, &id)?;
    app.runtime
        .delete_upstream_proxy(&row.owner_id, &id)
        .await?;
    app.record(&identity, "egress.proxy.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
