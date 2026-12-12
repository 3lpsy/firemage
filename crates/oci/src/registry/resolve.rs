use super::{
    download::{Kind, MAX_DOCUMENT},
    pull::Pull,
};
use firemage_errors::ExpectedContext;
use sha2::{Digest, Sha256};

impl Pull {
    /// The root manifest or index. Every pull asks the registry about it with its own
    /// credentials; cached bytes are used only after an authenticated HEAD names them.
    pub(super) async fn root(&mut self) -> anyhow::Result<Vec<u8>> {
        match self.registry.reference.digest().map(str::to_owned) {
            Some(digest) => self.pinned(&digest).await,
            None => self.tagged().await,
        }
    }

    async fn pinned(&mut self, digest: &str) -> anyhow::Result<Vec<u8>> {
        self.lease(digest);
        let slot = self.cache.slot(&self.source, digest).await?;
        if slot.is_marked()? {
            let url = self.registry.url("manifests", digest)?;
            if self.registry.head(&url).await?.confirmed() == Some(digest)
                && let Some(bytes) = slot.document(MAX_DOCUMENT)?
            {
                return Ok(bytes);
            }
        }
        let bytes = self.registry.fetch(Kind::Manifest, digest, None).await?;
        slot.store(&bytes).await?;
        Ok(bytes)
    }

    async fn tagged(&mut self) -> anyhow::Result<Vec<u8>> {
        let tag = self
            .registry
            .reference
            .tag()
            .expected(firemage_errors::Kind::Upstream, "missing OCI tag")?
            .to_owned();
        let url = self.registry.tag_url(&tag)?;
        let head = self.registry.head(&url).await?;
        let (digest, bytes) = match head.confirmed().map(str::to_owned) {
            // By digest, not tag, so a tag that moves between the two requests cannot mix them.
            Some(digest) => {
                let bytes = self.document(Kind::Manifest, &digest, None).await?;
                (digest, bytes)
            }
            None => {
                let bytes = self.registry.tag_bytes(&tag).await?;
                let digest = format!("sha256:{:x}", Sha256::digest(&bytes));
                self.lease(&digest);
                self.cache
                    .slot(&self.source, &digest)
                    .await?
                    .store(&bytes)
                    .await?;
                (digest, bytes)
            }
        };
        // Assigned only after verification, so a failed resolution leaves the tag unresolved.
        self.registry.reference = self.registry.reference.clone_with_digest(digest);
        Ok(bytes)
    }
}
