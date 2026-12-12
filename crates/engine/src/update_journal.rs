use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum UpdatePhase {
    Downloading,
    Preparing,
    Prepared,
    Replaced,
    Migrating,
    Complete,
    Failed,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateJournal {
    #[serde(default)]
    pub staged: Option<UpdateStage>,
    pub version: String,
    pub executable: PathBuf,
    pub previous: PathBuf,
    pub backup: PathBuf,
    pub phase: UpdatePhase,
    pub message: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateStage {
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
}
impl UpdateStage {
    /// Remove only the exact staged inode; retained previous binaries are separate entries.
    fn remove(&self, executable: &Path, previous: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.path.parent() == executable.parent()
                && self.path != executable
                && self.path != previous
                && self
                    .path
                    .file_name()
                    .is_some_and(|name| name.as_encoded_bytes().starts_with(b".firemage-update-")),
            "invalid staged update journal path"
        );
        let metadata = match std::fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            metadata.is_file() && metadata.dev() == self.device && metadata.ino() == self.inode,
            "staged update identity changed; refusing recovery cleanup"
        );
        let parent = self
            .path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("staged update has no parent directory"))?;
        std::fs::remove_file(&self.path)?;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
}
impl UpdateJournal {
    pub fn read(directory: &Path) -> anyhow::Result<Option<Self>> {
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(directory.join("server-update.json"))
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(file.metadata()?.is_file(), "invalid update journal");
        let mut bytes = Vec::new();
        file.take(16385).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() <= 16384, "oversized update journal");
        Ok(Some(serde_json::from_slice(&bytes)?))
    }
    pub fn save(&self, directory: &Path) -> anyhow::Result<()> {
        firemage_config::write_private(
            &directory.join("server-update.json"),
            &serde_json::to_vec(self)?,
        )?;
        std::fs::File::open(directory)?.sync_all()?;
        Ok(())
    }
    /// A migration checkpoint forbids silently returning to the old schema reader.
    pub(crate) fn before_database(directory: &Path) -> anyhow::Result<()> {
        let Some(mut journal) = Self::read(directory)? else {
            return Ok(());
        };
        if let Some(staged) = journal.staged.take() {
            staged.remove(&journal.executable, &journal.previous)?;
            journal.save(directory)?;
        }
        if matches!(
            journal.phase,
            UpdatePhase::Replaced | UpdatePhase::Migrating
        ) || (journal.phase == UpdatePhase::Prepared
            && journal.version == env!("CARGO_PKG_VERSION"))
        {
            anyhow::ensure!(
                journal.version == env!("CARGO_PKG_VERSION"),
                "update recovery requires version {}; preserve database backup at {}",
                journal.version,
                journal.backup.display()
            );
            journal.phase = UpdatePhase::Migrating;
            journal.message =
                "Starting the verified update; database migration may have begun".into();
            journal.save(directory)?;
        }
        if matches!(
            journal.phase,
            UpdatePhase::Downloading | UpdatePhase::Preparing | UpdatePhase::Prepared
        ) {
            journal.phase = UpdatePhase::Failed;
            journal.message =
                "Update interrupted before the replacement started; original executable retained"
                    .into();
            journal.save(directory)?;
        }
        Ok(())
    }
    pub fn fail_before_restart(directory: &Path, error: &str) -> anyhow::Result<()> {
        let Some(mut journal) = Self::read(directory)? else {
            return Ok(());
        };
        if matches!(
            journal.phase,
            UpdatePhase::Downloading | UpdatePhase::Preparing | UpdatePhase::Prepared
        ) {
            journal.phase = UpdatePhase::Failed;
            journal.message = format!("Update stopped before restart: {error}");
            journal.save(directory)?;
        }
        Ok(())
    }
    pub fn mark_ready(directory: &Path) -> anyhow::Result<()> {
        let Some(mut journal) = Self::read(directory)? else {
            return Ok(());
        };
        if journal.phase == UpdatePhase::Migrating {
            anyhow::ensure!(
                journal.version == env!("CARGO_PKG_VERSION"),
                "unexpected update version"
            );
            journal.phase = UpdatePhase::Complete;
            journal.message = "Update installed".into();
            journal.save(directory)?;
            journal.remove_earlier_recovery(directory);
        }
        Ok(())
    }
    /// No journal references an earlier update's recovery directory or previous binary, so a
    /// completed update removes them; cleanup only warns, since the update itself succeeded.
    fn remove_earlier_recovery(&self, directory: &Path) {
        let kinds = [
            (Some(directory), "update-recovery-", self.backup.parent()),
            (
                self.executable.parent(),
                ".firemage-update-",
                Some(self.previous.as_path()),
            ),
        ];
        for (parent, prefix, kept) in kinds {
            let (Some(parent), Some(kept)) = (parent, kept) else {
                continue;
            };
            if kept.parent() != Some(parent) {
                continue;
            }
            if let Err(error) = remove_older(parent, prefix, kept) {
                tracing::warn!(%error, prefix, "earlier update recovery files were not removed");
            }
        }
    }
}

// Removes `prefix` entries of `kept`'s kind that are over an hour older than it; the margin
// spares another instance's update in flight in a shared executable directory.
fn remove_older(parent: &Path, prefix: &str, kept: &Path) -> anyhow::Result<()> {
    let reference = std::fs::symlink_metadata(kept)?;
    let Some(cutoff) = reference
        .modified()?
        .checked_sub(std::time::Duration::from_secs(3600))
    else {
        return Ok(());
    };
    for entry in std::fs::read_dir(parent)? {
        let entry = entry?;
        // Not followed: a symlink is neither a directory nor a regular file here.
        let metadata = entry.metadata()?;
        if entry.path() == kept
            || !entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(prefix.as_bytes())
            || (metadata.is_dir(), metadata.is_file()) != (reference.is_dir(), reference.is_file())
            || metadata.modified()? >= cutoff
        {
            continue;
        }
        if metadata.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}
