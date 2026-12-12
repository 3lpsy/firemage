use super::client::REGISTRY_FAILED;
use super::{
    Registry,
    download::{MAX_DOCUMENT, read_bounded, verify},
};
use firemage_errors::ExpectedContext;
use firemage_trace_context::{Operation, Unit};
use oci_spec::image::{Descriptor, ImageIndex, ImageManifest};

pub(super) const ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json";

pub(crate) fn architecture() -> anyhow::Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("amd64"),
        "aarch64" => Ok("arm64"),
        _ => Err(firemage_errors::upstream!(
            "OCI VMs require an x86_64 or aarch64 host"
        )),
    }
}

/// The host platform's entry when `bytes` is an image index; `None` for an image manifest.
pub(super) fn platform_entry(bytes: &[u8]) -> anyhow::Result<Option<Descriptor>> {
    let document: serde_json::Value = serde_json::from_slice(bytes)
        .expected(firemage_errors::Kind::Upstream, "invalid OCI manifest")?;
    if !(document["schemaVersion"] == 2) {
        return Err(firemage_errors::upstream!(
            "unsupported OCI manifest schema"
        ));
    };
    if document.get("manifests").is_none() {
        return Ok(None);
    }
    let index: ImageIndex = serde_json::from_slice(bytes)
        .expected(firemage_errors::Kind::Upstream, "invalid OCI image index")?;
    let arch = architecture()?;
    let candidates: Vec<_> = index
        .manifests()
        .iter()
        .filter(|descriptor| {
            descriptor.platform().as_ref().is_some_and(|platform| {
                platform.os().to_string() == "linux"
                    && platform.architecture().to_string() == arch
                    && platform
                        .variant()
                        .as_deref()
                        .is_none_or(|v| v.is_empty() || (arch == "arm64" && v == "v8"))
            })
        })
        .collect();
    if !(candidates.len() == 1) {
        return Err(firemage_errors::upstream!(
            "OCI index must have exactly one compatible Linux platform"
        ));
    };
    if !(candidates[0].size() <= MAX_DOCUMENT) {
        return Err(firemage_errors::upstream!("OCI manifest exceeds 4 MiB"));
    };
    Ok(Some(candidates[0].clone()))
}

/// Parses an image manifest and checks its schema, config type, layer count and layer types.
pub(super) fn image_manifest(bytes: &[u8]) -> anyhow::Result<ImageManifest> {
    let manifest: ImageManifest = serde_json::from_slice(bytes).expected(
        firemage_errors::Kind::Upstream,
        "invalid OCI image manifest",
    )?;
    if !(manifest.schema_version() == 2 && manifest.artifact_type().is_none()) {
        return Err(firemage_errors::upstream!("unsupported OCI manifest"));
    };
    if !(manifest.layers().len() <= 256) {
        return Err(firemage_errors::upstream!(
            "OCI images may have at most 256 layers"
        ));
    };
    if !(matches!(
        manifest.config().media_type().to_string().as_str(),
        "application/vnd.oci.image.config.v1+json"
            | "application/vnd.docker.container.image.v1+json"
    )) {
        return Err(firemage_errors::upstream!(
            "unsupported OCI image configuration type"
        ));
    };
    for layer in manifest.layers() {
        if !(matches!(
            layer.media_type().to_string().as_str(),
            "application/vnd.oci.image.layer.v1.tar"
                | "application/vnd.oci.image.layer.v1.tar+gzip"
                | "application/vnd.oci.image.layer.v1.tar+zstd"
                | "application/vnd.docker.image.rootfs.diff.tar.gzip"
        )) {
            return Err(firemage_errors::upstream!(
                "unsupported OCI layer media type"
            ));
        };
        super::ensure_digest(layer.digest().as_ref())?;
    }
    Ok(manifest)
}

impl Registry {
    /// GETs a tag. The body must match any advertised digest; its own hash becomes the root.
    pub(super) async fn tag_bytes(&mut self, tag: &str) -> anyhow::Result<Vec<u8>> {
        Unit::new(Operation::RegistryManifest)
            .run_reported(self.tag_document(tag), |_| REGISTRY_FAILED)
            .await
    }

    async fn tag_document(&mut self, tag: &str) -> anyhow::Result<Vec<u8>> {
        let response = self.get(self.tag_url(tag)?, false).await?;
        let advertised = response
            .headers()
            .get("docker-content-digest")
            .map(|value| value.to_str().map(str::to_owned))
            .transpose()
            .expected(
                firemage_errors::Kind::Upstream,
                "invalid registry manifest digest header",
            )?;
        let bytes = read_bounded(response, MAX_DOCUMENT).await?;
        if let Some(digest) = advertised {
            verify(&bytes, &digest)?;
        }
        Ok(bytes)
    }
}
