use firemage_mount_types::{EntryKind, Limits, Manifest};
use std::io;

pub(crate) fn validate(manifest: &Manifest, limits: &Limits) -> io::Result<()> {
    firemage_mount_types::ensure_manifest_links(manifest).map_err(io::Error::other)?;
    if manifest.len() > limits.max_entries {
        return Err(io::Error::other("mount scan exceeds entry limit"));
    }
    let mut total = 0u64;
    for (path, entry) in manifest {
        for (index, byte) in path.as_bytes().iter().enumerate() {
            if *byte == b'/' {
                let parent =
                    firemage_mount_types::RelativePath::new(path.as_bytes()[..index].to_vec())
                        .map_err(io::Error::other)?;
                if !manifest
                    .get(&parent)
                    .is_some_and(|entry| matches!(entry.kind, EntryKind::Directory))
                {
                    return Err(io::Error::other(
                        "mount manifest contains a missing or non-directory parent",
                    ));
                }
            }
        }
        entry
            .ensure_valid(path, limits.max_file_bytes)
            .map_err(io::Error::other)?;
        if let Some(target) = &entry.hardlink
            && manifest.get(target).is_none_or(|leader| {
                leader.kind != entry.kind
                    || leader.mode != entry.mode
                    || leader.xattrs != entry.xattrs
                    || leader.hardlink.is_some()
            })
        {
            return Err(io::Error::other(
                "mount hardlink leader missing or inconsistent",
            ));
        }
        if let EntryKind::File { size, .. } = entry.kind {
            total = total
                .checked_add(size)
                .ok_or_else(|| io::Error::other("mount size overflow"))?;
        }
    }
    if total > limits.max_total_bytes {
        return Err(io::Error::other("mount scan exceeds size limit"));
    }
    Ok(())
}
