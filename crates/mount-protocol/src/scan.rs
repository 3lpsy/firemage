use firemage_mount_types::{Entry, EntryKind, Limits, Manifest, RelativePath};
use std::collections::BTreeSet;
use std::io;

/// One peer scan's frames, checked against the session limits as they arrive.
/// Entries and skipped paths share the entry limit, and no path may appear twice.
pub(crate) struct ScanFrames {
    limits: Limits,
    entries: Manifest,
    skipped: BTreeSet<RelativePath>,
    retained: BTreeSet<RelativePath>,
    total: u64,
}

impl ScanFrames {
    pub fn new(limits: &Limits) -> Self {
        Self {
            limits: limits.clone(),
            entries: Manifest::new(),
            skipped: BTreeSet::new(),
            retained: BTreeSet::new(),
            total: 0,
        }
    }

    pub fn entry(&mut self, path: RelativePath, entry: Entry) -> io::Result<()> {
        entry
            .ensure_valid(&path, self.limits.max_file_bytes)
            .map_err(io::Error::other)?;
        if let EntryKind::File { size, .. } = entry.kind {
            self.total = self
                .total
                .checked_add(size)
                .ok_or_else(|| io::Error::other("mount size overflow"))?;
        }
        if self.is_full()
            || self.total > self.limits.max_total_bytes
            || self.skipped.contains(&path)
            || self.entries.insert(path, entry).is_some()
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn skipped(&mut self, path: RelativePath) -> io::Result<()> {
        if self.is_full() || self.entries.contains_key(&path) || !self.skipped.insert(path) {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn retained(&mut self, path: RelativePath) -> io::Result<()> {
        if self.retained.len() >= self.limits.max_entries || !self.retained.insert(path) {
            return Err(invalid());
        }
        Ok(())
    }
    /// The manifest and bounded skipped/retained paths.
    pub fn finish(self) -> io::Result<(Manifest, Vec<RelativePath>, Vec<RelativePath>)> {
        if self.retained.iter().any(|path| {
            !self
                .entries
                .get(path)
                .is_some_and(|entry| matches!(entry.kind, EntryKind::Directory))
        }) {
            return Err(invalid());
        }
        Ok((
            self.entries,
            self.skipped.into_iter().collect(),
            self.retained.into_iter().collect(),
        ))
    }

    fn is_full(&self) -> bool {
        self.entries.len() + self.skipped.len() >= self.limits.max_entries
    }
}

fn invalid() -> io::Error {
    io::Error::other("invalid or oversized mount scan")
}
