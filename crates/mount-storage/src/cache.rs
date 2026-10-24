use crate::S3Storage;
use firemage_mount_types::{Digest, Manifest, RelativePath};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(crate) const POLL_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct Content {
    pub etag: String,
    pub size: u64,
    pub digest: Digest,
}
#[derive(Default)]
pub(crate) struct ScanCache {
    pub content: BTreeMap<String, Content>,
    pub manifest: Option<(Instant, Manifest)>,
    pub retained: Vec<RelativePath>,
}
impl S3Storage {
    pub(crate) fn cached_content(
        &self,
        key: &str,
        etag: &str,
        size: u64,
    ) -> anyhow::Result<Option<Digest>> {
        let cache = self
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("object cache lock failed"))?;
        Ok(cache
            .content
            .get(key)
            .filter(|entry| entry.etag == etag && entry.size == size)
            .map(|entry| entry.digest))
    }
    pub(crate) fn cache_content(&self, key: &str, content: Content) -> anyhow::Result<()> {
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("object cache lock failed"))?;
        if cache.content.len() >= self.grant.limits.max_entries && !cache.content.contains_key(key)
        {
            cache.content.clear();
        }
        cache.content.insert(key.into(), content);
        Ok(())
    }
    pub(crate) fn invalidate(&self, path: &RelativePath) -> anyhow::Result<()> {
        let key = self.grant.key(path)?;
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("object cache lock failed"))?;
        cache.manifest = None;
        cache.content.remove(&key);
        cache.content.remove(&format!("{key}/"));
        Ok(())
    }
}
