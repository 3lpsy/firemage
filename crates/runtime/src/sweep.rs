use crate::Runtime;
use std::path::{Path, PathBuf};

impl Runtime {
    /// Removes temps of interrupted private writes from the runtime's own record directories
    /// (jailer identities, base stamps, snapshot records) and OCI staging trees a crashed pull
    /// left in VM directories. Runs under the data directory lock, before any pull.
    pub fn sweep_private_temps(&self) -> anyhow::Result<()> {
        let data = self.config.data_dir();
        sweep(&data.join("jailer-identities"))?;
        for vm in directories(&data.join("vms"))? {
            sweep(&vm)?;
            sweep(&vm.join("snapshots"))?;
            sweep_oci_staging(&vm);
        }
        Ok(())
    }
}

/// Removes `.firemage-oci-*` directories directly inside `vm`. Never follows a symlink, and a
/// tree it cannot remove is logged rather than keeping the server from starting.
fn sweep_oci_staging(vm: &Path) {
    let entries = match read_dir(vm) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, vm = %vm.display(), "cannot list VM directory for OCI staging");
            return;
        }
    };
    for entry in entries.flatten() {
        let is_staging = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(".firemage-oci-"));
        if !is_staging || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        match std::fs::remove_dir_all(&path) {
            Ok(()) => tracing::info!(path = %path.display(), "removed stale OCI staging"),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "cannot remove stale OCI staging")
            }
        }
    }
}

/// Subdirectories of `path`; none when it does not exist yet.
fn directories(path: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Deletes `write_private` temps (`<name>.<6 random>.tmp`) directly inside `directory`.
fn sweep(directory: &Path) -> anyhow::Result<()> {
    for entry in read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let is_temp = entry.file_name().to_str().is_some_and(is_private_temp);
        if is_temp && entry.file_type()?.is_file() {
            std::fs::remove_file(&path)?;
            tracing::info!(path = %path.display(), "removed stale private write temp file");
        }
    }
    Ok(())
}

fn is_private_temp(name: &str) -> bool {
    name.strip_suffix(".tmp")
        .and_then(|stem| stem.rsplit_once('.'))
        .is_some_and(|(base, random)| {
            !base.is_empty()
                && random.len() == 6
                && random.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

/// `read_dir` that treats a missing directory as empty.
fn read_dir(
    path: &Path,
) -> anyhow::Result<impl Iterator<Item = std::io::Result<std::fs::DirEntry>>> {
    match std::fs::read_dir(path) {
        Ok(entries) => Ok(Some(entries).into_iter().flatten()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(None.into_iter().flatten())
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
#[path = "tests/sweep_tests.rs"]
mod tests;
