use anyhow::Context;
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
/// Canonicalizes `path` and requires it and every ancestor to be root-owned and protected.
pub fn ensure_trusted_path(path: &Path) -> anyhow::Result<PathBuf> {
    let path = std::fs::canonicalize(path)?;
    for parent in path.ancestors() {
        let meta = std::fs::metadata(parent)?;
        anyhow::ensure!(
            meta.uid() == 0 && meta.permissions().mode() & 0o022 == 0,
            "trusted paths must be root-owned and not group/world writable: {}",
            parent.display()
        );
    }
    Ok(path)
}
/// Resolves a VMM executable (bare name = PATH lookup) and requires a root-owned, protected path.
pub fn executable(path: &Path) -> anyhow::Result<PathBuf> {
    let path = if path.components().count() == 1 {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|p| p.join(path))
            .find(|p| p.is_file())
            .context("Firecracker or jailer binary not found in PATH")?
    } else {
        path.to_path_buf()
    };
    let path = ensure_trusted_path(&path)?;
    anyhow::ensure!(
        std::fs::metadata(&path)?.is_file(),
        "executable must be a regular file"
    );
    Ok(path)
}
