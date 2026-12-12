use super::{Registry, download::Kind, manifest};
use crate::{
    RegistryOptions,
    cache::{Cache, Lease, Source},
};
use oci_spec::image::{Descriptor, ImageManifest};
use std::{
    fs::File,
    time::{Duration, Instant},
};

/// Layer counters for the pull log.
#[derive(Default)]
pub(crate) struct Stats {
    pub cached_layers: u32,
    pub downloaded_layers: u32,
    pub downloaded_bytes: u64,
    pub download: Duration,
}

/// One image pull: the registry session, the cache as this pull's source sees it, and leases
/// that keep everything the pull touches from being pruned until it ends.
pub(crate) struct Pull {
    pub(super) registry: Registry,
    pub(super) cache: Cache,
    pub(super) source: Source,
    leases: Vec<Lease>,
    pub(crate) stats: Stats,
}

impl Pull {
    pub(crate) fn new(
        image: &str,
        options: &RegistryOptions,
        cache: Cache,
    ) -> anyhow::Result<Self> {
        let registry = Registry::new(image, options)?;
        let source = Source::new(
            &registry.origin,
            registry.reference.repository(),
            options.ca_pem.as_deref(),
        )
        .with_scope(
            options
                .routed_client
                .as_ref()
                .map_or("", |client| client.cache_scope()),
        );
        Ok(Self {
            registry,
            cache,
            source,
            leases: Vec::new(),
            stats: Stats::default(),
        })
    }
    /// Leases `digest` before any lookup, so a concurrent prune either ran first or skips it.
    pub(crate) fn lease(&mut self, digest: &str) {
        self.leases.push(self.cache.lease(digest));
    }
    /// This host's image manifest, through the index when the root is one.
    pub(crate) async fn manifest(&mut self) -> anyhow::Result<ImageManifest> {
        let root = self.root().await?;
        let bytes = match manifest::platform_entry(&root)? {
            Some(entry) => {
                self.document(Kind::Manifest, entry.digest().as_ref(), Some(entry.size()))
                    .await?
            }
            None => root,
        };
        manifest::image_manifest(&bytes)
    }
    pub(crate) async fn config(&mut self, descriptor: &Descriptor) -> anyhow::Result<Vec<u8>> {
        self.document(
            Kind::Blob,
            descriptor.digest().as_ref(),
            Some(descriptor.size()),
        )
        .await
    }
    /// A verified layer from the cache, or downloaded into it from this pull's registry.
    pub(crate) async fn layer(&mut self, descriptor: &Descriptor) -> anyhow::Result<File> {
        self.registry.options.ensure_authorized().await?;
        let slot = self
            .cache
            .slot(&self.source, descriptor.digest().as_ref())
            .await?;
        if let Some(file) = slot.layer(descriptor.size()).await? {
            self.registry.options.ensure_authorized().await?;
            self.stats.cached_layers += 1;
            return Ok(file);
        }
        let started = Instant::now();
        let temp = slot.temporary()?;
        self.registry.blob_into(descriptor, temp.as_file()).await?;
        self.registry.options.ensure_authorized().await?;
        let file = slot.publish(temp).await?;
        self.stats.downloaded_layers += 1;
        self.stats.downloaded_bytes += descriptor.size();
        self.stats.download += started.elapsed();
        Ok(file)
    }
    /// Document bytes by digest: cached when this source served them, else fetched and stored.
    pub(super) async fn document(
        &mut self,
        kind: Kind,
        digest: &str,
        size: Option<u64>,
    ) -> anyhow::Result<Vec<u8>> {
        self.registry.options.ensure_authorized().await?;
        let max = size.unwrap_or(super::download::MAX_DOCUMENT);
        if !(max <= super::download::MAX_DOCUMENT) {
            return Err(firemage_errors::upstream!("OCI document exceeds 4 MiB"));
        };
        self.lease(digest);
        let slot = self.cache.slot(&self.source, digest).await?;
        if let Some(bytes) = slot.document(max)? {
            self.registry.options.ensure_authorized().await?;
            if !(size.is_none_or(|size| bytes.len() as u64 == size)) {
                return Err(firemage_errors::upstream!("OCI content size mismatch"));
            };
            return Ok(bytes);
        }
        let bytes = self.registry.fetch(kind, digest, size).await?;
        self.registry.options.ensure_authorized().await?;
        slot.store(&bytes).await?;
        Ok(bytes)
    }
}
