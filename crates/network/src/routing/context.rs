use anyhow::{Context, ensure};
use std::{os::unix::fs::MetadataExt, path::Path};

pub(crate) const PROTOCOL: u32 = 242;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Installation {
    pub device: u64,
    pub inode: u64,
}

/// Host routing configuration and stable ownership of one data directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingContext {
    pub(crate) table: u32,
    pub(crate) priority: u32,
    pub(crate) installation: Installation,
}
impl RoutingContext {
    pub fn new(data_dir: &Path, table: u32, priority: u32) -> anyhow::Result<Self> {
        ensure!(
            !matches!(table, 0 | 253 | 254 | 255),
            "reserved routing table {table}"
        );
        ensure!(
            (1..=32_765).contains(&priority),
            "routing priority must be 1-32765"
        );
        let path = data_dir
            .canonicalize()
            .context("routing installation data directory")?;
        let metadata = path.metadata()?;
        ensure!(
            metadata.is_dir(),
            "routing installation path is not a directory"
        );
        Ok(Self {
            table,
            priority,
            installation: Installation {
                device: metadata.dev(),
                inode: metadata.ino(),
            },
        })
    }
    pub(crate) fn marker_name(&self) -> String {
        format!("fmrouting{}", self.table)
    }
    pub(crate) fn marker_comment(&self) -> String {
        format!("fmroute1|{}|{}|{PROTOCOL}", self.table, self.priority)
    }
}
