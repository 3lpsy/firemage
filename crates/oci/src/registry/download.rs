use super::Registry;
use super::client::REGISTRY_FAILED;
use firemage_errors::ExpectedContext;
use firemage_trace_context::{Operation, Unit};
use oci_spec::image::Descriptor;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// Bound on manifests, indexes and configs, whether fetched or read from the cache.
pub(crate) const MAX_DOCUMENT: u64 = 4 * 1024 * 1024;

pub(crate) fn ensure_digest(digest: &str) -> anyhow::Result<()> {
    if !(digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })) {
        return Err(firemage_errors::upstream!(
            "OCI content must use a lowercase SHA-256 digest"
        ));
    };
    Ok(())
}

pub(super) async fn read_bounded(
    mut response: reqwest::Response,
    max: u64,
) -> anyhow::Result<Vec<u8>> {
    if !(response.content_length().is_none_or(|size| size <= max)) {
        return Err(firemage_errors::upstream!(
            "OCI response exceeds its size limit"
        ));
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| firemage_errors::upstream!("OCI response stream failed"))?
    {
        if !((bytes.len() as u64).saturating_add(chunk.len() as u64) <= max) {
            return Err(firemage_errors::upstream!(
                "OCI response exceeds its size limit"
            ));
        };
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn verify(bytes: &[u8], digest: &str) -> anyhow::Result<()> {
    ensure_digest(digest)?;
    if !(format!("sha256:{:x}", Sha256::digest(bytes)) == digest) {
        return Err(firemage_errors::upstream!("OCI content digest mismatch"));
    };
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
        let op = match kind {
            Kind::Manifest => Operation::RegistryManifest,
            Kind::Blob => Operation::RegistryBlob,
        };
        Unit::new(op)
            .run_reported(self.fetch_document(kind, digest, size), |_| REGISTRY_FAILED)
            .await
    }

    async fn fetch_document(
        &mut self,
        kind: Kind,
        digest: &str,
        size: Option<u64>,
    ) -> anyhow::Result<Vec<u8>> {
        let max = size.unwrap_or(MAX_DOCUMENT);
        if !(max <= MAX_DOCUMENT) {
            return Err(firemage_errors::upstream!("OCI document exceeds 4 MiB"));
        };
        let (path, redirects) = match kind {
            Kind::Manifest => ("manifests", false),
            Kind::Blob => ("blobs", true),
        };
        let response = self.get(self.url(path, digest)?, redirects).await?;
        let bytes = read_bounded(response, max).await?;
        if !(size.is_none_or(|size| bytes.len() as u64 == size)) {
            return Err(firemage_errors::upstream!("OCI content size mismatch"));
        };
        verify(&bytes, digest)?;
        Ok(bytes)
    }

    /// Streams a blob into `file`, checking the declared size per chunk and the digest at the end.
    pub(super) async fn blob_into(
        &mut self,
        descriptor: &Descriptor,
        file: &std::fs::File,
    ) -> anyhow::Result<()> {
        Unit::new(Operation::RegistryBlob)
            .run_reported(self.stream_blob(descriptor, file), |_| REGISTRY_FAILED)
            .await
    }

    async fn stream_blob(
        &mut self,
        descriptor: &Descriptor,
        file: &std::fs::File,
    ) -> anyhow::Result<()> {
        let expected = descriptor.size();
        let digest = descriptor.digest().to_string();
        let mut response = self.get(self.url("blobs", &digest)?, true).await?;
        if !(response
            .content_length()
            .is_none_or(|size| size == expected))
        {
            return Err(firemage_errors::upstream!("OCI blob size mismatch"));
        };
        let mut file = tokio::fs::File::from_std(file.try_clone()?);
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| firemage_errors::upstream!("OCI blob stream failed"))?
        {
            size = size
                .checked_add(chunk.len() as u64)
                .expected(firemage_errors::Kind::Upstream, "OCI blob length overflow")?;
            if !(size <= expected) {
                return Err(firemage_errors::upstream!(
                    "OCI blob exceeds its declared size"
                ));
            };
            file.write_all(&chunk).await?;
            hasher.update(&chunk);
        }
        if !(size == expected) {
            return Err(firemage_errors::upstream!("OCI blob size mismatch"));
        };
        if !(format!("sha256:{:x}", hasher.finalize()) == digest) {
            return Err(firemage_errors::upstream!("OCI blob digest mismatch"));
        };
        file.flush().await?;
        Ok(())
    }
}
