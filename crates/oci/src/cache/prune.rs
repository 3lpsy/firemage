use super::{Cache, marks, store::is_missing};
use firemage_catalog_files::Entry;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::PoisonError,
    time::SystemTime,
};

/// Totals for the admin view. A blob that several sources served counts under each source
/// and once in the totals.
#[derive(Debug)]
pub struct Usage {
    pub max_bytes: u64,
    pub used_bytes: u64,
    pub blobs: u64,
    pub sources: Vec<SourceUsage>,
}

#[derive(Debug)]
pub struct SourceUsage {
    pub name: String,
    pub blobs: u64,
    pub bytes: u64,
    pub last_used: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct Pruned {
    pub removed_blobs: u64,
    pub removed_bytes: u64,
    pub remaining_bytes: u64,
}

/// What `footprint` reports for diagnostics.
#[derive(Debug, PartialEq, Eq)]
pub struct Footprint {
    pub bytes: u64,
    pub blobs: u64,
}

enum Eviction {
    Removed,
    Gone,
    Kept,
}

impl Cache {
    pub fn usage(&self) -> anyhow::Result<Usage> {
        let blobs: HashMap<String, Entry> = self
            .blobs()?
            .into_iter()
            .map(|entry| (format!("sha256:{}", entry.name), entry))
            .collect();
        let mut sources = Vec::new();
        for entry in self.sources()? {
            let Some(marks) = marks::read(&self.0.sources, &entry.name)? else {
                continue;
            };
            let used: Vec<_> = marks.digests.iter().filter_map(|d| blobs.get(d)).collect();
            if !used.is_empty() {
                sources.push(SourceUsage {
                    name: marks.name,
                    blobs: used.len() as u64,
                    bytes: used.iter().map(|entry| entry.size_bytes).sum(),
                    last_used: used.iter().map(|entry| entry.modified).max(),
                });
            }
        }
        sources.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Usage {
            max_bytes: self.0.max_bytes,
            used_bytes: blobs.values().map(|entry| entry.size_bytes).sum(),
            blobs: blobs.len() as u64,
            sources,
        })
    }
    /// Evicts unleased blobs, least recently used first, until the total fits the cap; `all`
    /// evicts every unleased blob. Then drops markers whose blob is gone.
    pub fn prune(&self, all: bool) -> anyhow::Result<Pruned> {
        let _prune = self.0.prune.lock().unwrap_or_else(PoisonError::into_inner);
        self.prune_locked(all)
    }
    /// The post-pull prune. `None` while another prune runs, which covers this pull too.
    pub fn prune_if_idle(&self) -> Option<anyhow::Result<Pruned>> {
        let _prune = self.0.prune.try_lock().ok()?;
        Some(self.prune_locked(false))
    }
    fn prune_locked(&self, all: bool) -> anyhow::Result<Pruned> {
        let mut entries = self.blobs()?;
        entries.sort_by_key(|entry| entry.modified);
        let mut pruned = Pruned {
            remaining_bytes: entries.iter().map(|entry| entry.size_bytes).sum(),
            ..Default::default()
        };
        let target = if all { 0 } else { self.0.max_bytes };
        for entry in entries {
            if pruned.remaining_bytes <= target {
                break;
            }
            match self.evict_unleased(&entry)? {
                Eviction::Kept => continue,
                Eviction::Gone => {}
                Eviction::Removed => {
                    pruned.removed_blobs += 1;
                    pruned.removed_bytes += entry.size_bytes;
                }
            }
            pruned.remaining_bytes -= entry.size_bytes;
        }
        self.sweep_marks()?;
        Ok(pruned)
    }
    // Removes one blob unless a pull leased it or used it after the listing.
    fn evict_unleased(&self, entry: &Entry) -> anyhow::Result<Eviction> {
        let leases = self.0.leases.lock();
        if leases.contains_key(&format!("sha256:{}", entry.name)) {
            return Ok(Eviction::Kept);
        }
        match self.0.blobs.file(&entry.name) {
            Ok(file) if file.metadata()?.modified()? != entry.modified => {
                return Ok(Eviction::Kept);
            }
            Err(error) if is_missing(&error) => return Ok(Eviction::Gone),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        match self.0.blobs.remove(&entry.name) {
            Ok(()) => Ok(Eviction::Removed),
            Err(error) if is_missing(&error) => Ok(Eviction::Gone),
            Err(error) => Err(error),
        }
    }
    // Drops markers of missing, unleased blobs and removes sources left with none.
    fn sweep_marks(&self) -> anyhow::Result<()> {
        let _marks = self.0.marks.lock().unwrap_or_else(PoisonError::into_inner);
        let present: HashSet<String> = self
            .blobs()?
            .into_iter()
            .map(|entry| format!("sha256:{}", entry.name))
            .collect();
        for entry in self.sources()? {
            let Some(mut marks) = marks::read(&self.0.sources, &entry.name)? else {
                continue;
            };
            let before = marks.digests.len();
            {
                let leases = self.0.leases.lock();
                marks
                    .digests
                    .retain(|digest| present.contains(digest) || leases.contains_key(digest));
            }
            if marks.digests.is_empty() {
                match self.0.sources.remove(&entry.name) {
                    Err(error) if !is_missing(&error) => return Err(error),
                    _ => {}
                }
            } else if marks.digests.len() != before {
                marks::write(&self.0.sources, &entry.name, &marks, true)?;
            }
        }
        Ok(())
    }
    fn blobs(&self) -> anyhow::Result<Vec<Entry>> {
        let mut entries = self.0.blobs.list()?;
        entries.retain(|entry| is_hex(&entry.name));
        Ok(entries)
    }
    fn sources(&self) -> anyhow::Result<Vec<Entry>> {
        let mut entries = self.0.sources.list()?;
        entries.retain(|entry| is_hex(&entry.name));
        Ok(entries)
    }
}

/// Read-only blob totals of the cache at `path`; `None` when it does not exist. Creates nothing.
pub fn footprint(path: &Path) -> std::io::Result<Option<Footprint>> {
    let entries = match std::fs::read_dir(path.join("blobs").join("sha256")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut footprint = Footprint { bytes: 0, blobs: 0 };
    for entry in entries {
        let entry = entry?;
        // A concurrent prune may remove a blob between the listing and this lstat.
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if entry.file_name().to_str().is_some_and(is_hex) && metadata.is_file() {
            footprint.bytes += metadata.len();
            footprint.blobs += 1;
        }
    }
    Ok(Some(footprint))
}

fn is_hex(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
