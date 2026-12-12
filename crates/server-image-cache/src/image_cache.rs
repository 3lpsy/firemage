use axum::{Json, extract::State};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire::{ImageCachePrune, ImageCachePruned, ImageCacheUsage};

/// Admins only: the shared cache holds content from every owner's pulls.
pub async fn usage(
    identity: Identity,
    State(runtime): State<Runtime>,
) -> Result<Json<ImageCacheUsage>> {
    identity.ensure_admin()?;
    Ok(Json(runtime.image_cache_usage().await?))
}

pub async fn prune(
    identity: Identity,
    State(runtime): State<Runtime>,
    Json(input): Json<ImageCachePrune>,
) -> Result<Json<ImageCachePruned>> {
    identity.ensure_admin()?;
    let pruned = runtime.prune_image_cache(input.all).await?;
    identity
        .record(&runtime, "image-cache.prune", "image-cache")
        .await?;
    Ok(Json(pruned))
}
