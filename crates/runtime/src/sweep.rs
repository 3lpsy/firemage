use crate::Runtime;
use std::path::{Path, PathBuf};

impl Runtime {
    /// Removes temps of interrupted private writes from the runtime's own record directories
    /// (jailer identities, base stamps, snapshot records), OCI staging trees a crashed pull left
    /// in VM directories, and Git checkouts. Runs under the data directory lock, before any fetch.
    pub fn sweep_private_temps(&self) -> anyhow::Result<()> {
        let data = self.config.data_dir();
        sweep(&data.join("jailer-identities"), None)?;
        for vm in directories(&data.join("vms"))? {
            let id = vm
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned);
            sweep(&vm, id.as_deref())?;
            sweep(&vm.join("snapshots"), id.as_deref())?;
            sweep_oci_staging(&vm, id.as_deref());
        }
        sweep_git_checkouts(&self.assets().git_checkout_dir());
        Ok(())
    }
}

/// Removes the checkouts interrupted Git imports left. Like OCI staging, a failure is logged
/// rather than keeping the server from starting.
fn sweep_git_checkouts(directory: &Path) {
    match std::fs::remove_dir_all(directory) {
        Ok(()) => tracing::info!(path = %directory.display(), "removed stale Git checkouts"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(%error, path = %directory.display(), "cannot remove stale Git checkouts")
        }
    }
}

/// Removes `.firemage-oci-*` directories directly inside `vm`, VM `id`'s directory. Never
/// follows a symlink; a tree it cannot remove is logged instead of keeping the server down.
fn sweep_oci_staging(vm: &Path, id: Option<&str>) {
    let entries = match read_dir(vm) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, vm = id, directory = %vm.display(), "cannot list VM directory for OCI staging");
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
            Ok(()) => tracing::info!(vm = id, path = %path.display(), "removed stale OCI staging"),
            Err(error) => {
                tracing::warn!(%error, vm = id, path = %path.display(), "cannot remove stale OCI staging")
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

/// Deletes `write_private` temps (`<name>.<6 random>.tmp`) directly inside `directory`, which
/// belongs to VM `vm` when given.
fn sweep(directory: &Path, vm: Option<&str>) -> anyhow::Result<()> {
    for entry in read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let is_temp = entry.file_name().to_str().is_some_and(is_private_temp);
        if is_temp && entry.file_type()?.is_file() {
            std::fs::remove_file(&path)?;
            tracing::info!(vm, path = %path.display(), "removed stale private write temp file");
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
mod tests;
