use crate::sys;
use firemage_mount_sync::changed;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::fd::AsRawFd,
};

// One bounded census proves every multi-linked scratch inode before cleanup starts.
pub(super) fn ensure_internal(
    root: i32,
    targets: &BTreeMap<(u64, u64), libc::stat>,
    max_entries: usize,
    checkpoint: &mut dyn FnMut() -> io::Result<()>,
    visit: &mut impl FnMut(&[u8], Option<&[u8]>) -> io::Result<()>,
) -> io::Result<()> {
    let mut counts: BTreeMap<_, u64> = targets
        .iter()
        .filter(|(_, stat)| stat.st_nlink > 1)
        .map(|(key, _)| (*key, 0))
        .collect();
    if counts.is_empty() {
        return Ok(());
    }
    let mut remaining = max_entries;
    let mut visited = BTreeSet::new();
    let mut pending = vec![(Vec::new(), 0usize, sys::stat(root)?)];
    while let Some((path, depth, expected)) = pending.pop() {
        checkpoint()?;
        visit(&path, None)?;
        if depth > 128 {
            return Err(io::Error::other("staging cleanup depth limit exceeded"));
        }
        let directory = if path.is_empty() {
            sys::duplicate(root)?
        } else {
            sys::open_beneath(root, &path, libc::O_RDONLY | libc::O_DIRECTORY)?
        };
        let opened = sys::stat(directory.as_raw_fd())?;
        if (expected.st_dev, expected.st_ino) != (opened.st_dev, opened.st_ino) {
            return Err(changed("staging census directory changed"));
        }
        if !visited.insert((opened.st_dev, opened.st_ino)) {
            return Err(changed("staging census directory was visited twice"));
        }
        let names = sys::list_bounded(directory.as_raw_fd(), remaining, checkpoint)?;
        remaining = remaining
            .checked_sub(names.len())
            .ok_or_else(|| io::Error::other("staging cleanup entry limit exceeded"))?;
        for name in names {
            checkpoint()?;
            visit(&path, Some(&name))?;
            let stat = sys::stat_at(directory.as_raw_fd(), &name)?;
            if let Some(count) = counts.get_mut(&(stat.st_dev, stat.st_ino)) {
                *count += 1;
            }
            if stat.st_mode & libc::S_IFMT == libc::S_IFDIR {
                let mut child = path.clone();
                if !child.is_empty() {
                    child.push(b'/');
                }
                child.extend_from_slice(&name);
                if child.len() >= 4096 || pending.len() >= max_entries {
                    return Err(io::Error::other("staging cleanup path limit exceeded"));
                }
                pending.push((child, depth + 1, stat));
            }
        }
    }
    if counts
        .iter()
        .any(|(key, count)| *count != targets[key].st_nlink)
    {
        return Err(io::Error::other(
            "staging hardlink reaches outside mount root",
        ));
    }
    Ok(())
}
