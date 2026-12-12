#![allow(unsafe_code)]
use crate::{
    AssetDirectoryMode, AssetInstallEntry, AssetInstallKind, AssetInstallManifest,
    AssetInstallPolicy, MAX_ENTRIES,
    archive::{self, Budget},
    directory::{Directory, mode_with_execute, ownership},
    files, receipts, tree,
};
use anyhow::{Context, ensure};
use std::{fs::File, io::Read, path::Path};

pub fn run_manifest(path: &Path) -> anyhow::Result<()> {
    let manifest = read_manifest(path)?;
    install(&manifest, Path::new("/firemage/input"), Path::new("/"))
}

pub(crate) fn read_manifest<T: serde::de::DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    let directory = Directory::open(path.parent().context("asset manifest has no parent")?)?;
    use std::os::unix::ffi::OsStrExt;
    let file = directory.open_file(
        path.file_name()
            .context("asset manifest has no filename")?
            .as_bytes(),
        libc::O_RDONLY,
        false,
    )?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= 4 * 1024 * 1024,
        "asset manifest is not a bounded regular file"
    );
    Ok(serde_json::from_reader(file.take(4 * 1024 * 1024 + 1))?)
}

// Separate roots make the same confined installation usable by the guest and native fixtures.
pub fn install(
    manifest: &AssetInstallManifest,
    seed_root: &Path,
    guest_root: &Path,
) -> anyhow::Result<()> {
    manifest.validate()?;
    let seed = Directory::open(seed_root)?;
    let guest = Directory::open(guest_root)?;
    let receipts = receipts::open(&guest)?;
    let _lock = receipts::lock(&receipts)?;
    let mut budget = Budget {
        bytes: manifest.maximum_bytes,
        entries: MAX_ENTRIES,
    };
    for entry in &manifest.entries {
        install_entry(&seed, &guest, &receipts, entry, &mut budget)
            .with_context(|| format!("asset installation failed at {}", entry.destination))?;
    }
    Ok(())
}

fn install_entry(
    seed: &Directory,
    guest: &Directory,
    receipts: &Directory,
    entry: &AssetInstallEntry,
    budget: &mut Budget,
) -> anyhow::Result<()> {
    let key = entry.receipt_key()?;
    if entry.install == AssetInstallPolicy::Once && receipts::is_installed(receipts, &key)? {
        return Ok(());
    }
    let source = seed.open_file(entry.source.as_bytes(), libc::O_RDONLY, true)?;
    ensure!(
        source.metadata()?.is_file(),
        "asset input must be a regular seed file"
    );
    match entry.kind {
        AssetInstallKind::File => {
            with_stage(guest, &entry.destination, &key, |stage, parent, name| {
                files::copy_file(source, stage, parent, name, &entry.into(), budget)
            })?;
        }
        AssetInstallKind::Git => install_git(source, guest, &key, entry, budget)?,
    }
    if entry.install == AssetInstallPolicy::Once {
        receipts::record(receipts, &key)?;
    }
    Ok(())
}

pub(crate) fn with_stage(
    guest: &Directory,
    destination: &str,
    key: &str,
    install: impl FnOnce(&Directory, &Directory, &[u8]) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let (parent, name) = guest.parent(&destination.as_bytes()[1..], true, false)?;
    with_stage_in(&parent, key, |stage, _| install(stage, &parent, &name))
}

fn with_stage_in(
    parent: &Directory,
    key: &str,
    install: impl FnOnce(&Directory, &[u8]) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let stage_name = format!(".firemage-asset-{key}");
    if parent.stat(stage_name.as_bytes())?.is_some() {
        ensure_private(&parent.child(stage_name.as_bytes(), true)?)?;
        tree::ensure_removable(parent, stage_name.as_bytes())?;
        tree::remove(parent, stage_name.as_bytes())?;
    }
    let stage = parent.ensure_directory(stage_name.as_bytes(), 0o700, true)?;
    ensure_private(&stage)?;
    let result = install(&stage, stage_name.as_bytes());
    let cleanup = tree::remove(parent, stage_name.as_bytes());
    result?;
    cleanup?;
    parent.sync()?;
    Ok(())
}

fn install_git(
    source: File,
    guest: &Directory,
    key: &str,
    entry: &AssetInstallEntry,
    budget: &mut Budget,
) -> anyhow::Result<()> {
    let (parent, name) = guest.parent(&entry.destination.as_bytes()[1..], true, false)?;
    let previous = parent.stat(&name)?;
    if let Some(stat) = previous {
        ensure!(
            stat.st_mode & libc::S_IFMT == libc::S_IFDIR,
            "Git asset destination must be a directory without symlinks"
        );
    }
    if entry.directory_mode == AssetDirectoryMode::Overlay && previous.is_some() {
        let destination = parent.child(&name, false)?;
        tree::ensure_contents_removable(&destination)?;
        // An overlay may target a volume root; stage inside it so publication stays on that disk.
        with_stage_in(&destination, key, |stage, stage_name| {
            let next = stage.ensure_directory(b"content", 0o700, true)?;
            archive::extract(source, &next, entry, budget)?;
            ensure!(
                next.stat(stage_name)?.is_none(),
                "Git asset entry conflicts with its installation staging directory"
            );
            tree::overlay(&next, &destination, entry, 0)
        })?;
        ownership(
            destination.fd(),
            entry.uid,
            entry.gid,
            mode_with_execute(entry.mode, 0o111),
        )?;
        destination.sync()?;
    } else {
        with_stage_in(&parent, key, |stage, _| {
            let next = stage.ensure_directory(b"content", 0o700, true)?;
            archive::extract(source, &next, entry, budget)?;
            tree::replace(stage, b"content", &parent, &name)?;
            ownership(
                next.fd(),
                entry.uid,
                entry.gid,
                mode_with_execute(entry.mode, 0o111),
            )?;
            next.sync()?;
            Ok(())
        })?;
    }
    Ok(())
}

pub(crate) fn ensure_private(directory: &Directory) -> anyhow::Result<()> {
    let stat = directory
        .stat(b".")?
        .context("asset private directory disappeared")?;
    ensure!(
        stat.st_uid == unsafe { libc::geteuid() } && stat.st_mode & 0o077 == 0,
        "asset state directory must be private and owned by the installer"
    );
    Ok(())
}
