use anyhow::Context;
use firemage_wire::SnapshotManifest;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

// The backup survives cancellation or failed process cleanup until an explicit rollback/commit.
pub(super) struct DiskSwap {
    directory: PathBuf,
    pub backup: PathBuf,
    old: Vec<String>,
    new: Vec<String>,
}
impl DiskSwap {
    pub fn install(
        directory: &Path,
        staged: &Path,
        manifest: &SnapshotManifest,
    ) -> anyhow::Result<Self> {
        let mut names: BTreeSet<String> = manifest
            .files
            .keys()
            .filter(|name| !matches!(name.as_str(), "state.bin" | "memory.bin"))
            .cloned()
            .collect();
        // A library restore replaces disks, so it must never revive a raw snapshot's old identity.
        names.insert("rootfs-generation".into());
        let mut managed = names.clone();
        managed.extend([
            "initrd".into(),
            "seed.ext4".into(),
            "oci-init-version".into(),
            "guest-boot.json".into(),
            "rootfs-generation".into(),
            "rootfs.ext4-resize".into(),
            "egress-bootstrap".into(),
            "mounts-frozen".into(),
        ]);
        for name in &managed {
            if let Ok(metadata) = std::fs::symlink_metadata(directory.join(name)) {
                anyhow::ensure!(
                    metadata.is_file(),
                    "existing VM resource is not a regular file: {name}"
                );
            }
        }
        let backup = tempfile::Builder::new()
            .prefix("restore-backup-")
            .tempdir_in(directory)?
            .keep();
        let mut swap = Self {
            directory: directory.into(),
            backup,
            old: Vec::new(),
            new: Vec::new(),
        };
        let result = (|| {
            for name in managed {
                let source = directory.join(&name);
                if source.try_exists()? {
                    std::fs::rename(source, swap.backup.join(&name))?;
                    swap.old.push(name);
                }
            }
            // Written once every original is in the backup, so recovery never removes one.
            let journal: Vec<&str> = names.iter().map(String::as_str).collect();
            firemage_config::write_private(
                &swap.backup.join(JOURNAL),
                journal.join("\n").as_bytes(),
            )?;
            for name in names {
                swap.new.push(name.clone());
                if name == "rootfs-generation" {
                    crate::edit::durable_write(
                        &directory.join(&name),
                        uuid::Uuid::new_v4().to_string().as_bytes(),
                    )?;
                } else {
                    std::fs::rename(staged.join(&name), directory.join(&name))?;
                }
            }
            anyhow::Ok(())
        })();
        if let Err(error) = result {
            swap.rollback()
                .context("restoring VM resources after installation failure")?;
            return Err(error);
        }
        Ok(swap)
    }
    pub fn rollback(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_committed(), "restored disks are already committed");
        for name in &self.new {
            match std::fs::remove_file(self.directory.join(name)) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        }
        self.new.clear();
        // Retire the deletion list before restoring originals so recovery can retry safely.
        remove_journal(&self.backup)?;
        while let Some(name) = self.old.last() {
            std::fs::rename(self.backup.join(name), self.directory.join(name))?;
            self.old.pop();
        }
        std::fs::remove_dir(&self.backup)?;
        Ok(())
    }
    pub fn commit(&mut self) -> anyhow::Result<()> {
        let committed = self
            .backup
            .with_file_name(format!("restore-committed-{}", uuid::Uuid::new_v4()));
        self.commit_to(&committed)
    }
    pub(super) fn is_committed(&self) -> bool {
        self.backup
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("restore-committed-"))
    }
    // Publish the commit before cleanup; a visible commit can never enter rollback.
    pub(super) fn commit_to(&mut self, committed: &Path) -> anyhow::Result<()> {
        std::fs::File::open(&self.backup)?.sync_all()?;
        std::fs::File::open(&self.directory)?.sync_all()?;
        std::fs::rename(&self.backup, committed)?;
        self.backup = committed.into();
        std::fs::File::open(&self.directory)?.sync_all()?;
        if let Err(error) = std::fs::remove_dir_all(&self.backup) {
            tracing::warn!(error = %error, "snapshot restore backup cleanup failed");
        }
        Ok(())
    }
    /// Rolls back a swap a crashed restore left behind, from its backup and journal.
    pub fn recover(directory: &Path, backup: &Path) -> anyhow::Result<()> {
        let journal = match std::fs::read_to_string(backup.join(JOURNAL)) {
            Ok(journal) => journal,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let mut old = Vec::new();
        for entry in std::fs::read_dir(backup)? {
            let entry = entry?;
            let name = entry.file_name().into_string().ok();
            let name = name.filter(|name| is_resource_name(name));
            let name = name.context("unexpected entry in restore backup")?;
            // Dot entries are the journal and its interrupted private-write temp.
            if name.starts_with('.') {
                if name != JOURNAL {
                    std::fs::remove_file(entry.path())?;
                }
                continue;
            }
            old.push(name);
        }
        let new: Vec<String> = journal.lines().map(str::to_owned).collect();
        anyhow::ensure!(
            new.iter().all(|name| is_resource_name(name)),
            "invalid restore backup journal"
        );
        let mut swap = Self {
            directory: directory.into(),
            backup: backup.into(),
            old,
            new,
        };
        swap.rollback()
    }
}

const JOURNAL: &str = ".installed";

fn remove_journal(backup: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(backup.join(JOURNAL)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

// A plain file name inside the VM directory: no separators or dot entries.
fn is_resource_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !matches!(name, "." | "..")
}

const DIAGNOSTICS: [&str; 2] = ["firecracker.log", "firecracker-stderr.log"];

/// Keeps one previous copy of each Firecracker diagnostic log as `<name>.before-restore`,
/// replacing the copy from the last restore; both restore paths call this before relaunching.
pub(crate) fn preserve_diagnostics(directory: &Path) -> anyhow::Result<()> {
    remove_legacy_copies(directory)?;
    for name in DIAGNOSTICS {
        let path = directory.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) => {
                anyhow::ensure!(metadata.is_file(), "VM diagnostics must be regular files");
                std::fs::rename(path, directory.join(format!("{name}.before-restore")))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

// Earlier releases wrote `<name>.before-restore-<uuid>` per restore; drop them once.
fn remove_legacy_copies(directory: &Path) -> anyhow::Result<()> {
    let mut removed = 0usize;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let is_legacy = DIAGNOSTICS.iter().any(|name| {
            file_name
                .to_string_lossy()
                .starts_with(&format!("{name}.before-restore-"))
        });
        if is_legacy && entry.file_type()?.is_file() {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    if removed > 0 {
        tracing::info!(
            directory = %directory.display(),
            removed,
            "removed legacy restore diagnostics"
        );
    }
    Ok(())
}
