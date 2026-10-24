use crate::{MANIFEST_VERSION, types::relative_path};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE_MANIFEST_PATH: &str = "firemage/file-installs.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileInstallManifest {
    pub version: u32,
    pub maximum_bytes: u64,
    pub entries: Vec<FileInstallEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileInstallEntry {
    pub source: String,
    pub destination: String,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

impl FileInstallManifest {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            self.version == MANIFEST_VERSION,
            "unsupported file manifest version"
        );
        ensure!(
            self.maximum_bytes > 0 && self.maximum_bytes <= 32 * 1024 * 1024 * 1024,
            "invalid file installation limit"
        );
        ensure!(self.entries.len() <= 4096, "too many boot files");
        let mut destinations = std::collections::BTreeSet::new();
        for entry in &self.entries {
            entry.validate()?;
            ensure!(
                destinations.insert(Path::new(&entry.destination)),
                "duplicate file destination"
            );
        }
        for destination in &destinations {
            for ancestor in destination.ancestors().skip(1) {
                ensure!(
                    !destinations.contains(ancestor),
                    "file destinations overlap"
                );
            }
        }
        Ok(())
    }
}

impl FileInstallEntry {
    pub fn validate(&self) -> anyhow::Result<()> {
        relative_path(self.source.as_bytes())?;
        let destination = self
            .destination
            .strip_prefix('/')
            .context("file destination must be absolute")?;
        relative_path(destination.as_bytes())?;
        let destination = Path::new(destination);
        for reserved in [
            "dev",
            "proc",
            "sys",
            "firemage/input",
            "run/firemage-control",
            "run/firemage-mounts",
            crate::RECEIPT_DIRECTORY,
        ] {
            let reserved = Path::new(reserved);
            ensure!(
                !destination.starts_with(reserved) && !reserved.starts_with(destination),
                "file destination overlaps reserved guest state"
            );
        }
        ensure!(self.mode & !0o777 == 0, "invalid file permissions");
        ensure!(
            self.uid != u32::MAX && self.gid != u32::MAX,
            "invalid file ownership"
        );
        Ok(())
    }
}

impl From<&crate::AssetInstallEntry> for FileInstallEntry {
    fn from(entry: &crate::AssetInstallEntry) -> Self {
        Self {
            source: entry.source.clone(),
            destination: entry.destination.clone(),
            uid: entry.uid,
            gid: entry.gid,
            mode: entry.mode,
        }
    }
}
