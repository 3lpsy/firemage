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
mod tests {
    use super::walk;
    use firemage_wire::{GuestDirectory, GuestFileEntry, GuestFileKind};

    fn entry(inode: u32, name: &str, kind: GuestFileKind) -> GuestFileEntry {
        GuestFileEntry {
            inode,
            name: name.into(),
            kind,
            size_bytes: None,
            uid: 0,
            gid: 0,
            mode: 0o644,
        }
    }
    fn image() -> Vec<GuestDirectory> {
        let dir = |inode, entries| GuestDirectory {
            inode,
            entries,
            max_file_bytes: 1,
        };
        vec![
            dir(
                2,
                vec![
                    entry(12, "firemage", GuestFileKind::Directory),
                    entry(13, "etc.txt", GuestFileKind::File),
                ],
            ),
            dir(12, vec![entry(14, "output", GuestFileKind::Directory)]),
            dir(
                14,
                vec![
                    entry(15, "result", GuestFileKind::File),
                    entry(16, "link", GuestFileKind::Symlink),
                ],
            ),
        ]
    }

    #[tokio::test]
    async fn walker_resolves_paths_and_refuses_non_directories() {
        let image = image();
        let lookup = |inode: u32| {
            let found = image.iter().find(|d| d.inode == inode).cloned();
            async move { found.ok_or_else(|| anyhow::anyhow!("no such directory")) }
        };
        assert_eq!(
            walk(lookup, "firemage/output/result")
                .await
                .unwrap()
                .unwrap()
                .inode,
            15
        );
        assert_eq!(walk(lookup, "etc.txt").await.unwrap().unwrap().inode, 13);
        assert!(
            walk(lookup, "firemage/output/missing")
                .await
                .unwrap()
                .is_none()
        );
        assert!(walk(lookup, "nope/result").await.unwrap().is_none());
        assert!(walk(lookup, "etc.txt/child").await.is_err());
        assert!(walk(lookup, "../etc").await.is_err());
        assert!(walk(lookup, "/etc").await.is_err());
    }
}
