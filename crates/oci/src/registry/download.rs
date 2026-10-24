use super::Registry;
use anyhow::{Context, ensure};
use oci_spec::image::Descriptor;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// Bound on manifests, indexes and configs, whether fetched or read from the cache.
pub(crate) const MAX_DOCUMENT: u64 = 4 * 1024 * 1024;

pub(crate) fn ensure_digest(digest: &str) -> anyhow::Result<()> {
    ensure!(
        digest
            .strip_prefix("sha256:")
            .is_some_and(|hex| hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))),
        "OCI content must use a lowercase SHA-256 digest"
    );
    Ok(())
}

pub(super) async fn read_bounded(
    mut response: reqwest::Response,
    max: u64,
) -> anyhow::Result<Vec<u8>> {
    ensure!(
        response.content_length().is_none_or(|size| size <= max),
        "OCI response exceeds its size limit"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("OCI response stream failed"))?
    {
        ensure!(
            (bytes.len() as u64).saturating_add(chunk.len() as u64) <= max,
            "OCI response exceeds its size limit"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn verify(bytes: &[u8], digest: &str) -> anyhow::Result<()> {
    ensure_digest(digest)?;
    ensure!(
        format!("sha256:{:x}", Sha256::digest(bytes)) == digest,
        "OCI content digest mismatch"
    );
    Ok(())
}

/// What a digest names: manifests never follow redirects, blobs may go to a CDN.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Manifest,
    Blob,
}

impl Registry {
    /// A verified document of at most 4 MiB, exactly `size` bytes when the descriptor gives one.
    pub(super) async fn fetch(
        &mut self,
        kind: Kind,
        digest: &str,
        size: Option<u64>,
    ) -> anyhow::Result<Vec<u8>> {
        let max = size.unwrap_or(MAX_DOCUMENT);
        ensure!(max <= MAX_DOCUMENT, "OCI document exceeds 4 MiB");
        let (path, redirects) = match kind {
            Kind::Manifest => ("manifests", false),
            Kind::Blob => ("blobs", true),
        };
        let response = self.get(self.url(path, digest)?, redirects).await?;
        let bytes = read_bounded(response, max).await?;
        ensure!(
            size.is_none_or(|size| bytes.len() as u64 == size),
            "OCI content size mismatch"
        );
        verify(&bytes, digest)?;
        Ok(bytes)
    }

    /// Streams a blob into `file`, checking the declared size per chunk and the digest at the end.
    pub(super) async fn blob_into(
        &mut self,
        descriptor: &Descriptor,
        file: &std::fs::File,
    ) -> anyhow::Result<()> {
        let expected = descriptor.size();
        let digest = descriptor.digest().to_string();
        let mut response = self.get(self.url("blobs", &digest)?, true).await?;
        ensure!(
            response
                .content_length()
                .is_none_or(|size| size == expected),
            "OCI blob size mismatch"
        );
        let mut file = tokio::fs::File::from_std(file.try_clone()?);
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("OCI blob stream failed"))?
        {
            size = size
                .checked_add(chunk.len() as u64)
                .context("OCI blob length overflow")?;
            ensure!(size <= expected, "OCI blob exceeds its declared size");
            file.write_all(&chunk).await?;
            hasher.update(&chunk);
        }
        ensure!(size == expected, "OCI blob size mismatch");
        ensure!(
            format!("sha256:{:x}", hasher.finalize()) == digest,
            "OCI blob digest mismatch"
        );
        file.flush().await?;
        Ok(())
    }
}
