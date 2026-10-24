use crate::{
    AssetInstallEntry, MAX_DEPTH, MAX_ENTRIES,
    directory::{Directory, mode_with_execute, ownership},
};
use anyhow::ensure;

fn visit(
    root: &Directory,
    remaining: &mut usize,
    depth: usize,
    remove: bool,
) -> anyhow::Result<()> {
    ensure!(
        depth <= MAX_DEPTH,
        "existing asset directory exceeds depth limit"
    );
    for name in root.names()? {
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| anyhow::anyhow!("existing asset directory exceeds entry limit"))?;
        let Some(stat) = root.stat(&name)? else {
            continue;
        };
        let directory = stat.st_mode & libc::S_IFMT == libc::S_IFDIR;
        if directory {
            let child = root.child(&name, true)?;
            visit(&child, remaining, depth + 1, remove)?;
        } else {
            root.open_file(&name, libc::O_PATH, true)?;
        }
        if remove {
            root.unlink(&name, directory)?;
        }
    }
    Ok(())
}

pub(crate) fn ensure_removable(parent: &Directory, name: &[u8]) -> anyhow::Result<()> {
    let mut remaining = MAX_ENTRIES;
    if let Some(stat) = parent.stat(name)? {
        if stat.st_mode & libc::S_IFMT == libc::S_IFDIR {
            visit(&parent.child(name, true)?, &mut remaining, 0, false)?;
        } else {
            parent.open_file(name, libc::O_PATH, true)?;
        }
    }
    Ok(())
}

pub(crate) fn ensure_contents_removable(directory: &Directory) -> anyhow::Result<()> {
    let mut remaining = MAX_ENTRIES;
    visit(directory, &mut remaining, 0, false)
}

pub(crate) fn remove(parent: &Directory, name: &[u8]) -> anyhow::Result<()> {
    let mut remaining = MAX_ENTRIES;
    if let Some(stat) = parent.stat(name)? {
        let directory = stat.st_mode & libc::S_IFMT == libc::S_IFDIR;
        if directory {
            visit(&parent.child(name, true)?, &mut remaining, 0, true)?;
        } else {
            parent.open_file(name, libc::O_PATH, true)?;
        }
        parent.unlink(name, directory)?;
    }
    Ok(())
}

// Rename exchange keeps the old destination reachable until publication is complete.
pub(crate) fn replace(
    source: &Directory,
    name: &[u8],
    destination: &Directory,
    target: &[u8],
) -> anyhow::Result<()> {
    ensure_removable(destination, target)?;
    let exists = destination.stat(target)?.is_some();
    source.rename(name, destination, target, exists)?;
    source.sync()?;
    destination.sync()?;
    if exists {
        remove(source, name)?;
    }
    Ok(())
}

pub(crate) fn overlay(
    source: &Directory,
    destination: &Directory,
    settings: &AssetInstallEntry,
    depth: usize,
) -> anyhow::Result<()> {
    ensure!(depth <= MAX_DEPTH, "asset overlay exceeds depth limit");
    for name in source.names()? {
        let source_stat = source
            .stat(&name)?
            .ok_or_else(|| anyhow::anyhow!("staged asset disappeared"))?;
        let target_stat = destination.stat(&name)?;
        let merge = name != b".git"
            && source_stat.st_mode & libc::S_IFMT == libc::S_IFDIR
            && target_stat.is_some_and(|stat| stat.st_mode & libc::S_IFMT == libc::S_IFDIR);
        if merge {
            let child = destination.child(&name, true)?;
            overlay(&source.child(&name, true)?, &child, settings, depth + 1)?;
            ownership(
                child.fd(),
                settings.uid,
                settings.gid,
                mode_with_execute(settings.mode, 0o111),
            )?;
            child.sync()?;
        } else {
            replace(source, &name, destination, &name)?;
        }
    }
    destination.sync()?;
    Ok(())
}
