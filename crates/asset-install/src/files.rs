use crate::{
    FileInstallEntry, FileInstallManifest, MAX_ENTRIES,
    archive::Budget,
    directory::{Directory, ownership},
    install, receipts, tree,
};
use anyhow::{Context, ensure};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, os::fd::AsRawFd, path::Path};

pub fn run_file_manifest(path: &Path) -> anyhow::Result<()> {
    let manifest = install::read_manifest(path)?;
    install_files(&manifest, Path::new("/firemage/input"), Path::new("/"))
}

// Validate all entries before creating directories or publishing any destination.
pub fn install_files(
    manifest: &FileInstallManifest,
    seed_root: &Path,
    guest_root: &Path,
) -> anyhow::Result<()> {
    manifest.validate()?;
    let seed = Directory::open(seed_root)?;
    let guest = Directory::open(guest_root)?;
    let state = receipts::open(&guest)?;
    let _lock = receipts::lock(&state)?;
    let mut budget = Budget {
        bytes: manifest.maximum_bytes,
        entries: MAX_ENTRIES,
    };
    for entry in &manifest.entries {
        let result = (|| {
            let source = seed.open_file(entry.source.as_bytes(), libc::O_RDONLY, true)?;
            ensure!(
                source.metadata()?.is_file(),
                "file input must be a regular seed file"
            );
            let key = hex::encode(Sha256::digest(serde_json::to_vec(entry)?));
            install::with_stage(&guest, &entry.destination, &key, |stage, parent, name| {
                copy_file(source, stage, parent, name, entry, &mut budget)
            })
        })();
        result.with_context(|| format!("file installation failed at {}", entry.destination))?;
    }
    Ok(())
}

pub(crate) fn copy_file(
    mut source: File,
    stage: &Directory,
    parent: &Directory,
    name: &[u8],
    entry: &FileInstallEntry,
    budget: &mut Budget,
) -> anyhow::Result<()> {
    let length = source.metadata()?.len();
    budget.debit(length)?;
    budget.node()?;
    let mut file = stage.create_file(b"content")?;
    ensure!(
        std::io::copy(&mut (&mut source).take(length + 1), &mut file)? == length,
        "file input changed while copying"
    );
    ownership(file.as_raw_fd(), entry.uid, entry.gid, entry.mode)?;
    file.sync_all()?;
    if let Some(stat) = parent.stat(name)? {
        ensure!(
            stat.st_mode & libc::S_IFMT != libc::S_IFDIR,
            "file destination is a directory"
        );
    }
    tree::replace(stage, b"content", parent, name)
}
