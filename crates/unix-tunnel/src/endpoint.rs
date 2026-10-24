use crate::ReservedPeers;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Host configuration only. Portable policies refer to named grants instead.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostEndpoint {
    pub path: PathBuf,
    pub uid: u32,
    pub gid: u32,
    /// Locks the socket peer; `None` discovers it from the socket owner on each new inode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_uid: Option<u32>,
    /// Identities discovery refuses, from host configuration.
    #[serde(skip)]
    pub reserved: ReservedPeers,
}

impl HostEndpoint {
    pub fn ensure_valid(&self) -> Result<()> {
        ensure!(
            self.uid > 0
                && self.uid < u32::MAX
                && self.gid > 0
                && self.gid < u32::MAX
                && self.peer_uid.is_none_or(|uid| uid < u32::MAX),
            "invalid Unix socket host identity"
        );
        crate::path::ensure_syntax(&self.path)
    }
}
