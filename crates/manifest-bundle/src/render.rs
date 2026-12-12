use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_errors::ExpectedContext;
use firemage_manifest::{RelPath, Upload};
use firemage_wire::{BUNDLE_MAX_BYTES, ManifestBundle, ManifestDocument};
use sha2::{Digest, Sha256};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

/// A rendered bundle: the document to apply and the file-backed entries it references.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub document: ManifestDocument,
    pub uploads: Vec<BundleUpload>,
}

/// One file-backed kernel or asset with the bytes the bundle carried for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleUpload {
    pub target: UploadTarget,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadTarget {
    Kernel { name: String, alias: String },
    Asset { alias: String, filename: String },
}

/// Writes the bundle into a private temporary directory, loads and resolves it with only its
/// own variables, and returns the document with its uploads. Blocking: call off the runtime.
pub fn render(bundle: &ManifestBundle) -> anyhow::Result<Rendered> {
    bundle.validate()?;
    for name in bundle.variables.keys() {
        firemage_manifest::ensure_env_name(name)?;
    }
    // tempfile creates the directory 0700 and removes it with everything in it on drop.
    let dir = tempfile::Builder::new()
        .prefix("firemage-bundle-")
        .tempdir()?;
    write_files(dir.path(), bundle)?;
    let entry = dir
        .path()
        .join(RelPath::new(bundle.manifest.clone())?.as_str());
    let plan = firemage_manifest::with_variables(bundle.variables.clone(), || {
        let mut resolved = firemage_manifest::load(&entry)?.resolve()?;
        // A bundle carries no secret values: env and file secrets only name existing secrets,
        // and the server never looks at its own environment or files for them.
        for secret in &mut resolved.secrets {
            secret.env = None;
            secret.file = None;
        }
        resolved.validate()?;
        resolved.plan()
    })?;
    plan.document.validate(false)?;
    let uploads = plan
        .uploads
        .into_iter()
        .map(upload)
        .collect::<anyhow::Result<_>>()?;
    Ok(Rendered {
        document: plan.document,
        uploads,
    })
}

fn write_files(root: &Path, bundle: &ManifestBundle) -> anyhow::Result<()> {
    let mut total = 0usize;
    for (path, encoded) in &bundle.files {
        let relative = RelPath::new(path.clone())?;
        let bytes = STANDARD
            .decode(encoded)
            .context_invalid(format!("bundle file {path} is not base64"))?;
        total = total.saturating_add(bytes.len());
        firemage_errors::ensure_valid!(
            total <= BUNDLE_MAX_BYTES,
            "a bundle carries at most {BUNDLE_MAX_BYTES} bytes"
        );
        let target = root.join(relative.as_str());
        if let Some(parent) = target.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        // create_new refuses a second key naming the same file through another spelling.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&target)
            .context_invalid(format!("bundle file {path} cannot be written"))?;
        std::io::Write::write_all(&mut file, &bytes)?;
    }
    Ok(())
}

fn upload(upload: Upload) -> anyhow::Result<BundleUpload> {
    let (target, path) = match upload {
        Upload::Kernel { name, alias, path } => (UploadTarget::Kernel { name, alias }, path),
        Upload::Asset {
            alias,
            filename,
            path,
        } => (UploadTarget::Asset { alias, filename }, path),
    };
    let bytes = std::fs::read(&path)?;
    Ok(BundleUpload {
        sha256: hex::encode(Sha256::digest(&bytes)),
        target,
        bytes,
    })
}
