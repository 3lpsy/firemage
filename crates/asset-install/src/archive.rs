#![allow(unsafe_code)]
use crate::archive_validation::{ensure_link, ensure_metadata_path, ensure_resolves_beneath};
use crate::{
    AssetInstallEntry, MAX_DEPTH, MAX_ENTRIES,
    directory::{Directory, check, cstring, mode_with_execute, ownership},
    types::relative_path,
};
use anyhow::{Context, ensure};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    os::fd::AsRawFd,
};

pub(crate) struct Budget {
    pub(crate) bytes: u64,
    pub(crate) entries: usize,
}

impl Budget {
    pub(crate) fn debit(&mut self, bytes: u64) -> anyhow::Result<()> {
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .context("asset installation exceeds expanded byte limit")?;
        Ok(())
    }
    pub(crate) fn node(&mut self) -> anyhow::Result<()> {
        self.entries = self
            .entries
            .checked_sub(1)
            .context("asset installation exceeds entry limit")?;
        Ok(())
    }
}

pub(crate) fn extract(
    file: File,
    root: &Directory,
    settings: &AssetInstallEntry,
    budget: &mut Budget,
) -> anyhow::Result<()> {
    let overhead = (MAX_ENTRIES as u64) * 8192;
    ensure!(
        file.metadata()?.len() <= budget.bytes.saturating_add(overhead),
        "asset archive exceeds encoded byte limit"
    );
    let mut archive = tar::Archive::new(file);
    let mut explicit = HashSet::new();
    let mut nodes = HashSet::new();
    let mut symlinks = Vec::new();
    let mut long_path = None;
    let mut long_link = None;
    let mut headers = 0usize;
    for entry in archive.entries()?.raw(true) {
        let mut entry = entry?;
        headers += 1;
        ensure!(
            headers <= MAX_ENTRIES * 3,
            "asset archive has too many headers"
        );
        let kind = entry.header().entry_type();
        if kind.is_gnu_longname() || kind.is_gnu_longlink() {
            ensure!(entry.size() <= 4097, "asset archive name is too long");
            let mut name = Vec::new();
            entry.read_to_end(&mut name)?;
            if name.last() == Some(&0) {
                name.pop();
            }
            let slot = if kind.is_gnu_longname() {
                &mut long_path
            } else {
                &mut long_link
            };
            ensure!(slot.is_none(), "duplicate asset archive name header");
            *slot = Some(name);
            continue;
        }
        ensure!(
            kind.is_file() || kind.is_dir() || kind.is_symlink(),
            "unsupported asset archive entry type"
        );
        let mut path = long_path
            .take()
            .unwrap_or_else(|| entry.path_bytes().into_owned());
        while path.starts_with(b"./") {
            path.drain(..2);
        }
        if kind.is_dir() && path.last() == Some(&b'/') {
            path.pop();
        }
        if kind.is_dir() && (path.is_empty() || path == b".") {
            continue;
        }
        relative_path(&path)?;
        ensure!(
            explicit.insert(path.clone()),
            "duplicate asset archive path"
        );
        for (index, byte) in path
            .iter()
            .enumerate()
            .chain(std::iter::once((path.len(), &b'/')))
        {
            if *byte == b'/' && nodes.insert(path[..index].to_vec()) {
                budget.node()?;
            }
        }
        ensure_metadata_path(&path, kind.is_symlink())?;
        let (parent, name) = root.parent(&path, true, true)?;
        if kind.is_dir() {
            ensure!(entry.size() == 0, "asset directory has unexpected content");
            parent.ensure_directory(&name, 0o700, true)?;
        } else if kind.is_file() {
            budget.debit(entry.size())?;
            let mut output = parent.create_file(&name)?;
            let copied = std::io::copy(&mut entry, &mut output)?;
            ensure!(copied == entry.size(), "truncated asset archive file");
            let mode = mode_with_execute(settings.mode, entry.header().mode()?);
            ownership(output.as_raw_fd(), settings.uid, settings.gid, mode)?;
            output.flush()?;
            output.sync_all()?;
        } else {
            ensure!(entry.size() == 0, "asset symlink has unexpected content");
            let target = long_link
                .take()
                .or_else(|| entry.link_name_bytes().map(|value| value.into_owned()))
                .context("asset symlink has no target")?;
            ensure_link(&path, &target)?;
            let encoded_target = cstring(&target)?;
            let encoded_name = cstring(&name)?;
            check(unsafe {
                libc::symlinkat(encoded_target.as_ptr(), parent.fd(), encoded_name.as_ptr())
            })?;
            check(unsafe {
                libc::fchownat(
                    parent.fd(),
                    encoded_name.as_ptr(),
                    settings.uid,
                    settings.gid,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            })?;
            symlinks.push(path);
        }
        ensure!(long_link.is_none(), "link metadata on a non-symlink asset");
    }
    ensure!(
        long_path.is_none() && long_link.is_none(),
        "truncated asset archive metadata"
    );
    for path in symlinks {
        ensure_resolves_beneath(root, &path)?;
    }
    ensure!(
        root.child(b".git", true).is_ok(),
        "Git asset needs a standalone .git directory"
    );
    finish_directories(root, settings, 0)?;
    Ok(())
}

fn finish_directories(
    root: &Directory,
    settings: &AssetInstallEntry,
    depth: usize,
) -> anyhow::Result<()> {
    ensure!(depth <= MAX_DEPTH, "asset directory exceeds depth limit");
    for name in root.names()? {
        if root
            .stat(&name)?
            .is_some_and(|stat| stat.st_mode & libc::S_IFMT == libc::S_IFDIR)
        {
            let directory = root.child(&name, true)?;
            finish_directories(&directory, settings, depth + 1)?;
            ownership(
                directory.fd(),
                settings.uid,
                settings.gid,
                mode_with_execute(settings.mode, 0o111),
            )?;
            directory.sync()?;
        }
    }
    root.sync()?;
    Ok(())
}
