use crate::{App, error::Result, identity::Identity};
use axum::{Json, extract::State};
use firemage_wire::{ImageCachePrune, ImageCachePruned, ImageCacheUsage};

/// Admins only: the shared cache holds content from every owner's pulls.
pub async fn usage(identity: Identity, State(app): State<App>) -> Result<Json<ImageCacheUsage>> {
    identity.ensure_admin()?;
    Ok(Json(app.runtime.image_cache_usage().await?))
}

pub async fn prune(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<ImageCachePrune>,
) -> Result<Json<ImageCachePruned>> {
    identity.ensure_admin()?;
    let pruned = app.runtime.prune_image_cache(input.all).await?;
    app.record(&identity, "image-cache.prune", "image-cache")
        .await?;
    Ok(Json(pruned))
}
