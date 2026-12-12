use crate::{
    Cache, RegistryOptions,
    extract::{self, ExtractionBudget},
    registry::Pull,
};
use anyhow::Context;
use firemage_errors::ExpectedContext;
use oci_spec::image::ImageConfiguration;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct Image {
    directory: tempfile::TempDir,
    root: PathBuf,
    process: serde_json::Value,
    budget: ExtractionBudget,
}

impl Image {
    pub fn rootfs(&self) -> &Path {
        &self.root
    }
    pub fn process(&self) -> &serde_json::Value {
        &self.process
    }
    pub fn has_file(&self, path: &str) -> anyhow::Result<bool> {
        extract::has_file(&self.root, path)
    }
    /// Apply guest metadata only after all layers and host-generated boot files are ready.
    pub fn finalize(&self) -> anyhow::Result<()> {
        extract::finalize(&self.root, &self.budget)
    }
}

/// A command override is supplied at boot; image defaults remain unchanged in the result.
pub async fn unpack(
    image: &str,
    parent: &Path,
    options: &RegistryOptions,
    max_bytes: u64,
    command_override: Option<&[String]>,
) -> anyhow::Result<Image> {
    if !((16 * 1024 * 1024..=64 * 1024 * 1024 * 1024).contains(&max_bytes)) {
        return Err(anyhow::anyhow!("invalid OCI extraction size limit"));
    };
    tokio::time::timeout(
        std::time::Duration::from_secs(1800),
        firemage_trace_context::operation_result(
            firemage_trace_context::Operation::ImageFetch,
            unpack_inner(image, parent, options, max_bytes, command_override),
        ),
    )
    .await
    .expected(
        firemage_errors::Kind::Upstream,
        "OCI image preparation exceeded 30 minutes",
    )?
}

async fn unpack_inner(
    image: &str,
    parent: &Path,
    options: &RegistryOptions,
    max_bytes: u64,
    command_override: Option<&[String]>,
) -> anyhow::Result<Image> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let directory = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .prefix(".firemage-oci-")
        .tempdir_in(std::path::absolute(parent)?)?;
    // Without the host cache, a private one lives and goes with this staging directory.
    let cache = match &options.cache {
        Some(cache) => cache.clone(),
        None => Cache::open(&directory.path().join("cache"), 0)?,
    };
    let mut pull = Pull::new(image, options, cache)?;
    let manifest = pull.manifest().await?;
    let config = pull.config(manifest.config()).await?;
    let config: ImageConfiguration = serde_json::from_slice(&config).expected(
        firemage_errors::Kind::Upstream,
        "invalid OCI image configuration",
    )?;
    if !(config.os().to_string() == "linux"
        && config.architecture().to_string() == crate::registry::architecture()?)
    {
        return Err(firemage_errors::upstream!(
            "OCI image does not match the host Linux platform"
        ));
    };
    if !(config.rootfs().typ() == "layers"
        && config.rootfs().diff_ids().len() == manifest.layers().len())
    {
        return Err(firemage_errors::upstream!(
            "OCI configuration layer digests do not match the manifest"
        ));
    };
    let process = crate::process::process(&config, command_override)?;
    let root = directory.path().join("rootfs");
    std::fs::DirBuilder::new().mode(0o700).create(&root)?;
    let mut result = Image {
        directory,
        root,
        process,
        budget: ExtractionBudget::new(max_bytes, 1_000_000),
    };
    for layer in manifest.layers() {
        pull.lease(layer.digest().as_ref());
    }
    let mut remaining = max_bytes;
    let mut extract = Duration::ZERO;
    for (layer, diff_id) in manifest.layers().iter().zip(config.rootfs().diff_ids()) {
        // Cached and downloaded layers charge the same download budget.
        if !(layer.size() <= remaining) {
            return Err(firemage_errors::upstream!(
                "OCI download exceeds its size limit"
            ));
        };
        remaining -= layer.size();
        let archive = pull.layer(layer).await?;
        let media_type = layer.media_type().to_string();
        let diff_id = diff_id.clone();
        let started = Instant::now();
        // The blocking worker owns the temporary tree, including when its caller is cancelled.
        result = tokio::task::spawn_blocking(move || -> anyhow::Result<Image> {
            extract::apply_layer(
                &result.root,
                archive,
                result.directory.path(),
                &media_type,
                &diff_id,
                &mut result.budget,
            )?;
            Ok(result)
        })
        .await
        .context("OCI extraction worker failed")??;
        extract += started.elapsed();
    }
    let stats = &pull.stats;
    tracing::info!(
        layers = manifest.layers().len(),
        cached_layers = stats.cached_layers,
        downloaded_layers = stats.downloaded_layers,
        downloaded_bytes = stats.downloaded_bytes,
        download_ms = stats.download.as_millis() as u64,
        extract_ms = extract.as_millis() as u64,
        "OCI image layers ready"
    );
    Ok(result)
}
