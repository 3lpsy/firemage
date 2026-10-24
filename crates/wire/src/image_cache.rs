use serde::{Deserialize, Serialize};

/// `GET /v1/host/image-cache`: the shared OCI layer cache. A blob that several sources served
/// counts under each source and once in the totals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageCacheUsage {
    pub max_bytes: u64,
    pub used_bytes: u64,
    pub blobs: u64,
    pub sources: Vec<ImageCacheSource>,
}

/// One registry repository the cache holds content from, as `host[:port]/repository`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageCacheSource {
    pub name: String,
    pub blobs: u64,
    pub bytes: u64,
    /// Unix seconds of the most recent use of any of its blobs.
    pub last_used: Option<i64>,
}

/// `POST /v1/host/image-cache/prune`: `all` removes every blob no pull is using.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageCachePrune {
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageCachePruned {
    pub removed_blobs: u64,
    pub removed_bytes: u64,
    pub remaining_bytes: u64,
}
