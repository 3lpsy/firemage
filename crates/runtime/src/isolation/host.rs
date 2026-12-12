use anyhow::Context;
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
pub(crate) fn own(path: &Path, uid: u32, mode: u32) -> anyhow::Result<()> {
    own_as(path, uid, uid, mode)
}
pub(crate) fn own_as(path: &Path, uid: u32, gid: u32, mode: u32) -> anyhow::Result<()> {
    anyhow::ensure!(
        !std::fs::symlink_metadata(path)?.file_type().is_symlink(),
        "refusing symlink in jail"
    );
    std::os::unix::fs::chown(path, Some(uid), Some(gid))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

pub(crate) fn ensure_allowed_path(
    path: &Path,
    roots: &[PathBuf],
    strict: bool,
) -> anyhow::Result<PathBuf> {
    firemage_errors::ensure_valid!(
        path.is_absolute()
            && path
                .components()
                .all(|part| !matches!(part, std::path::Component::ParentDir)),
        "host asset/socket path must be absolute without traversal"
    );
    let canonical = match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) if !strict && error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::canonicalize(path.parent().context("missing host path parent")?)?
                .join(path.file_name().context("missing host filename")?)
        }
        Err(error) => return Err(error.into()),
    };
    for root in roots {
        let root = std::fs::canonicalize(root)?;
        anyhow::ensure!(
            std::fs::metadata(&root)?.is_dir(),
            "allowed asset/socket root must be a directory"
        );
        if canonical.starts_with(&root) {
            if strict {
                for parent in canonical.ancestors() {
                    let metadata = std::fs::metadata(parent)?;
                    anyhow::ensure!(
                        metadata.uid() == 0 && metadata.mode() & 0o022 == 0,
                        "allowed host paths must be root-owned and not group/world writable: {}",
                        parent.display()
                    );
                    if parent == root {
                        break;
                    }
                }
            }
            return Ok(canonical);
        }
    }
    Err(firemage_errors::invalid!(
        "host path is outside configured local_asset_roots or external_socket_roots"
    ))
}
