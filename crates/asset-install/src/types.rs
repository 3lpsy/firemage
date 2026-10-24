use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MANIFEST_VERSION: u32 = 1;
pub const MAX_ENTRIES: usize = 100_000;
pub const MAX_DEPTH: usize = 64;
pub const RECEIPT_DIRECTORY: &str = "var/lib/firemage/asset-installs";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetInstallManifest {
    #[serde(default = "version")]
    pub version: u32,
    pub maximum_bytes: u64,
    pub entries: Vec<AssetInstallEntry>,
}

fn version() -> u32 {
    MANIFEST_VERSION
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetInstallEntry {
    pub attachment_id: String,
    pub asset_id: String,
    pub source: String,
    pub destination: String,
    pub kind: AssetInstallKind,
    pub install: AssetInstallPolicy,
    pub directory_mode: AssetDirectoryMode,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetInstallKind {
    File,
    Git,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetInstallPolicy {
    EveryStart,
    Once,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetDirectoryMode {
    Replace,
    Overlay,
}

impl AssetInstallManifest {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            self.version == MANIFEST_VERSION,
            "unsupported asset manifest version"
        );
        ensure!(
            self.maximum_bytes > 0 && self.maximum_bytes <= 32 * 1024 * 1024 * 1024,
            "invalid asset installation limit"
        );
        ensure!(self.entries.len() <= 4096, "too many asset attachments");
        let mut ids = std::collections::HashSet::new();
        let mut destinations = std::collections::BTreeSet::new();
        for entry in &self.entries {
            entry.validate()?;
            ensure!(
                ids.insert(&entry.attachment_id),
                "duplicate asset attachment identity"
            );
            ensure!(
                destinations.insert(Path::new(&entry.destination)),
                "duplicate asset destination"
            );
        }
        for destination in &destinations {
            let mut parent = destination.parent();
            while let Some(path) = parent {
                ensure!(!destinations.contains(path), "asset destinations overlap");
                parent = path.parent();
            }
        }
        Ok(())
    }
}

impl AssetInstallEntry {
    pub fn validate(&self) -> anyhow::Result<()> {
        for id in [&self.attachment_id, &self.asset_id] {
            ensure!(
                id.len() == 36
                    && id.bytes().enumerate().all(|(index, byte)| {
                        if [8, 13, 18, 23].contains(&index) {
                            byte == b'-'
                        } else {
                            byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
                        }
                    }),
                "invalid asset installation identity"
            );
        }
        relative_path(self.source.as_bytes())?;
        let relative = self
            .destination
            .strip_prefix('/')
            .context("asset destination must be absolute")?;
        relative_path(relative.as_bytes())?;
        let path = Path::new(relative);
        for reserved in [
            "dev",
            "proc",
            "sys",
            "firemage",
            "run/firemage-control",
            "run/firemage-mounts",
            RECEIPT_DIRECTORY,
        ] {
            let reserved = Path::new(reserved);
            ensure!(
                !path.starts_with(reserved) && !reserved.starts_with(path),
                "asset destination overlaps reserved guest state"
            );
        }
        ensure!(self.mode & !0o777 == 0, "invalid asset permissions");
        ensure!(
            self.uid != u32::MAX && self.gid != u32::MAX,
            "invalid asset ownership"
        );
        Ok(())
    }

    pub(crate) fn receipt_key(&self) -> anyhow::Result<String> {
        use sha2::{Digest, Sha256};
        let identity = serde_json::to_vec(&(
            "firemage-asset-install-v1",
            &self.attachment_id,
            &self.asset_id,
            &self.destination,
            self.kind,
            self.directory_mode,
            self.uid,
            self.gid,
            self.mode,
        ))?;
        Ok(hex::encode(Sha256::digest(identity)))
    }
}

pub(crate) fn relative_path(path: &[u8]) -> anyhow::Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 4096
            && !path.iter().any(|byte| *byte < 32 || *byte == 127),
        "invalid asset path"
    );
    let components: Vec<_> = path.split(|byte| *byte == b'/').collect();
    ensure!(
        components.len() <= MAX_DEPTH
            && components
                .iter()
                .all(|part| !part.is_empty() && *part != b"." && *part != b".."),
        "asset path escapes its root or exceeds depth limit"
    );
    Ok(())
}
