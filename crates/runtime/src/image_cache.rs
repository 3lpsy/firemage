use crate::Runtime;
use firemage_wire::{ImageCachePruned, ImageCacheSource, ImageCacheUsage};

impl Runtime {
    /// The host's shared OCI layer cache. Opened on first use, which sweeps interrupted
    /// downloads before any pull can start one.
    async fn oci_cache(&self) -> anyhow::Result<&firemage_oci::Cache> {
        self.oci_cache
            .get_or_try_init(|| async {
                let path = self.config.data_dir().join("oci-cache");
                let max_bytes = self.config.oci_cache_max_bytes();
                crate::spawn_blocking_operation(move || firemage_oci::Cache::open(&path, max_bytes))
                    .await?
            })
            .await
    }
    /// The cache for one pull; `None` leaves the pull a private one when the cache cannot open.
    pub(crate) async fn pull_cache(&self) -> Option<firemage_oci::Cache> {
        match self.oci_cache().await {
            Ok(cache) => Some(cache.clone()),
            Err(error) => {
                tracing::warn!(error = %format_args!("{error:#}"), "OCI layer cache unavailable; pulling without it");
                None
            }
        }
    }
    /// Callers authorize: the server requires an admin, direct mode is the host owner.
    pub async fn image_cache_usage(&self) -> anyhow::Result<ImageCacheUsage> {
        let cache = self.oci_cache().await?.clone();
        let usage = crate::spawn_blocking_operation(move || cache.usage()).await??;
        let sources = usage
            .sources
            .into_iter()
            .map(|source| ImageCacheSource {
                name: source.name,
                blobs: source.blobs,
                bytes: source.bytes,
                last_used: source.last_used.and_then(unix_seconds),
            })
            .collect();
        Ok(ImageCacheUsage {
            max_bytes: usage.max_bytes,
            used_bytes: usage.used_bytes,
            blobs: usage.blobs,
            sources,
        })
    }
    /// Callers authorize, as for `image_cache_usage`.
    pub async fn prune_image_cache(&self, all: bool) -> anyhow::Result<ImageCachePruned> {
        let cache = self.oci_cache().await?.clone();
        let pruned = crate::spawn_blocking_operation(move || cache.prune(all)).await??;
        Ok(ImageCachePruned {
            removed_blobs: pruned.removed_blobs,
            removed_bytes: pruned.removed_bytes,
            remaining_bytes: pruned.remaining_bytes,
        })
    }
}

/// Prunes after a pull without delaying it; a prune already running covers this pull too.
pub(crate) fn prune_after_pull(cache: firemage_oci::Cache) {
    crate::spawn_blocking_operation(move || {
        if let Some(Err(error)) = cache.prune_if_idle() {
            tracing::warn!(error = %format_args!("{error:#}"), "OCI layer cache prune failed");
        }
    });
}

fn unix_seconds(time: std::time::SystemTime) -> Option<i64> {
    let seconds = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(seconds).ok()
}
