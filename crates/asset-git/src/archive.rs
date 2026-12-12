use crate::transport::Operation;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom},
    os::unix::fs::PermissionsExt,
    path::{Component, Path},
};

pub(crate) fn create(
    root: &Path,
    mut output: tempfile::NamedTempFile,
    operation: &Operation,
) -> anyhow::Result<(tempfile::NamedTempFile, u64, String)> {
    let mut archive = tar::Builder::new(output.as_file_mut());
    archive.follow_symlinks(false);
    let mut budget = (0u64, 0usize);
    // Symlink targets are checked as resolved paths, so the root must be resolved too.
    let root = std::fs::canonicalize(root)?;
    append(&mut archive, &root, &root, operation, &mut budget, 0)?;
    archive.finish()?;
    drop(archive);
    let size = output.as_file().metadata()?.len();
    firemage_errors::ensure_valid!(
        size <= operation.context.maximum_bytes,
        "Git archive exceeds asset limit"
    );
    output.as_file_mut().seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let read = output.as_file_mut().read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    output.as_file_mut().seek(SeekFrom::Start(0))?;
    Ok((output, size, hex::encode(hash.finalize())))
}
fn append(
    archive: &mut tar::Builder<&mut std::fs::File>,
    root: &Path,
    directory: &Path,
    operation: &Operation,
    budget: &mut (u64, usize),
    depth: usize,
) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(depth <= 64, "Git checkout nesting limit exceeded");
    let mut entries = std::fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        operation.ensure_active()?;
        budget.1 += 1;
        firemage_errors::ensure_valid!(budget.1 <= 100_000, "Git checkout entry limit exceeded");
        let path = entry.path();
        let relative = path.strip_prefix(root)?;
        let metadata = entry.metadata()?;
        let kind = entry.file_type()?;
        let mut header = tar::Header::new_gnu();
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_mode(metadata.permissions().mode() & 0o777);
        if kind.is_dir() {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            header.set_cksum();
            archive.append_data(&mut header, relative, std::io::empty())?;
            append(archive, root, &path, operation, budget, depth + 1)?;
        } else if kind.is_symlink() {
            let target = std::fs::read_link(&path)?;
            firemage_errors::ensure_valid!(
                !target.is_absolute(),
                "Git checkout contains an absolute symlink"
            );
            ensure_confined(root, &path, &target)?;
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            archive.append_link(&mut header, relative, &target)?;
        } else {
            firemage_errors::ensure_valid!(kind.is_file(), "unsupported Git checkout entry");
            budget.0 = budget
                .0
                .checked_add(metadata.len())
                .ok_or_else(|| firemage_errors::invalid!("Git checkout size overflow"))?;
            firemage_errors::ensure_valid!(
                budget.0 <= operation.context.maximum_bytes,
                "Git checkout exceeds asset limit"
            );
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(metadata.len());
            header.set_cksum();
            archive.append_data(&mut header, relative, std::fs::File::open(&path)?)?;
        }
    }
    Ok(())
}

/// Refuses a symlink whose target leaves `root` at any step. Components that exist resolve as
/// the kernel would; from the first that does not, the rest apply lexically, so a dangling
/// link (a generated file, an uninitialized submodule) is kept rather than failing the import.
fn ensure_confined(root: &Path, link: &Path, target: &Path) -> anyhow::Result<()> {
    let parent = link
        .parent()
        .ok_or_else(|| firemage_errors::invalid!("Git checkout symlink has no parent"))?;
    let mut resolved = std::fs::canonicalize(parent)?;
    let mut is_dangling = false;
    for component in target.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                if !is_dangling {
                    match std::fs::canonicalize(&resolved) {
                        Ok(real) => resolved = real,
                        Err(_) => is_dangling = true,
                    }
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(firemage_errors::invalid!(
                    "Git checkout contains an absolute symlink"
                ));
            }
        }
        firemage_errors::ensure_valid!(
            resolved.starts_with(root),
            "Git checkout symlink escapes its directory"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
