use crate::backend::Backend;
use firemage_wire::{
    GUEST_ROOT_INODE, GuestDirectory, GuestFileEntry, GuestFileKind, ensure_guest_path,
};

/// Walks `path` component by component from the root inode using `directory(inode)`.
/// `None` when a component is missing; an error when one is not a directory.
pub async fn walk<F, Fut>(directory: F, path: &str) -> anyhow::Result<Option<GuestFileEntry>>
where
    F: Fn(u32) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<GuestDirectory>>,
{
    ensure_guest_path(path)?;
    let mut inode = GUEST_ROOT_INODE;
    let mut current: Option<GuestFileEntry> = None;
    for component in path.split('/') {
        if let Some(entry) = &current {
            anyhow::ensure!(
                entry.kind == GuestFileKind::Directory,
                "{} is not a directory",
                entry.name
            );
            inode = entry.inode;
        }
        let listing = directory(inode).await?;
        match listing
            .entries
            .into_iter()
            .find(|entry| entry.name == component)
        {
            Some(entry) => current = Some(entry),
            None => return Ok(None),
        }
    }
    Ok(current)
}

/// Resolves a guest path to its entry through the backend.
pub async fn resolve(
    backend: &Backend,
    id: &str,
    path: &str,
    run: Option<&str>,
) -> anyhow::Result<Option<GuestFileEntry>> {
    walk(|inode| backend.guest_directory(id, inode, run), path).await
}

/// Lists a guest directory by path (`None` = root).
pub async fn list(
    backend: &Backend,
    id: &str,
    path: Option<&str>,
    run: Option<&str>,
) -> anyhow::Result<GuestDirectory> {
    let inode = match path {
        None => GUEST_ROOT_INODE,
        Some(path) => {
            let entry = resolve(backend, id, path, run)
                .await?
                .ok_or_else(|| anyhow::anyhow!("{path}: not found"))?;
            anyhow::ensure!(
                entry.kind == GuestFileKind::Directory,
                "{path} is not a directory"
            );
            entry.inode
        }
    };
    backend.guest_directory(id, inode, run).await
}

/// Reads one regular guest file by path; `None` when it does not exist.
pub async fn read_file(
    backend: &Backend,
    id: &str,
    path: &str,
    run: Option<&str>,
) -> anyhow::Result<Option<Vec<u8>>> {
    let Some(entry) = resolve(backend, id, path, run).await? else {
        return Ok(None);
    };
    anyhow::ensure!(
        entry.kind == GuestFileKind::File,
        "{path} is not a regular file"
    );
    Ok(Some(backend.guest_download(id, entry.inode, run).await?))
}

#[cfg(test)]
mod tests;
