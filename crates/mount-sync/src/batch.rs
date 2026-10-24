use crate::Endpoint;
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const MAX_BATCH_OPERATIONS: usize = 32;
pub const MAX_BATCH_BYTES: u64 = 1024 * 1024;
pub const MAX_BATCH_METADATA: usize = 64 * 1024;

/// A batch creates independent ordinary files under one existing parent.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchEntry {
    pub path: RelativePath,
    pub desired: Entry,
}

pub trait BatchInput {
    /// Supply exactly one reader at a time, in the declared operation order.
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry>;
}

#[derive(Debug)]
pub struct BatchOutcome {
    pub entries: Vec<Entry>,
    /// Only an acknowledged shared parent barrier supplies this evidence.
    pub parent_flushes: Option<u64>,
}

impl BatchOutcome {
    pub fn ensure_valid(&self, requested: &[BatchEntry], max_file_bytes: u64) -> io::Result<()> {
        if self.entries.len() != requested.len()
            || self.parent_flushes.is_some_and(|count| count != 1)
        {
            return Err(io::Error::other("invalid mount batch acknowledgment"));
        }
        for (entry, requested) in self.entries.iter().zip(requested) {
            entry
                .ensure_valid(&requested.path, max_file_bytes)
                .map_err(io::Error::other)?;
            if entry.kind != requested.desired.kind
                || entry.hardlink != requested.desired.hardlink
                || entry
                    .xattrs
                    .iter()
                    .any(|(name, value)| requested.desired.xattrs.get(name) != Some(value))
            {
                return Err(io::Error::other(
                    "mount batch acknowledgment changed content",
                ));
            }
        }
        Ok(())
    }
}

pub fn batch_parent(path: &RelativePath) -> &[u8] {
    let bytes = path.as_bytes();
    bytes
        .iter()
        .rposition(|byte| *byte == b'/')
        .map_or(&[][..], |end| &bytes[..end])
}

pub fn ensure_batch(entries: &[BatchEntry], max_file_bytes: u64) -> io::Result<()> {
    if entries.is_empty() || entries.len() > MAX_BATCH_OPERATIONS {
        return Err(io::Error::other("invalid mount batch count"));
    }
    let mut bytes = 0u64;
    for (index, entry) in entries.iter().enumerate() {
        entry
            .desired
            .ensure_valid(&entry.path, max_file_bytes)
            .map_err(io::Error::other)?;
        let EntryKind::File { size, .. } = entry.desired.kind else {
            return Err(io::Error::other("mount batch requires ordinary files"));
        };
        if entry.desired.hardlink.is_some()
            || batch_parent(&entry.path) != batch_parent(&entries[0].path)
            || entries[..index]
                .iter()
                .any(|previous| previous.path == entry.path)
        {
            return Err(io::Error::other(
                "mount batch paths are not independent siblings",
            ));
        }
        bytes = bytes
            .checked_add(size)
            .filter(|total| *total <= MAX_BATCH_BYTES)
            .ok_or_else(|| io::Error::other("mount batch exceeds content limit"))?;
    }
    serde_json::to_writer(MetadataLimit(0), entries).map_err(io::Error::other)
}

struct MetadataLimit(usize);
impl Write for MetadataLimit {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_add(bytes.len())
            .filter(|size| *size <= MAX_BATCH_METADATA)
            .ok_or_else(|| io::Error::other("mount batch exceeds metadata limit"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn apply_batch_sequential<E: Endpoint + ?Sized>(
    endpoint: &mut E,
    entries: &[BatchEntry],
    input: &mut dyn BatchInput,
) -> io::Result<BatchOutcome> {
    ensure_batch(entries, MAX_BATCH_BYTES)?;
    let mut committed = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        committed.push(input.with_reader(index, &mut |reader| {
            endpoint.apply(&entry.path, None, &entry.desired, reader)
        })?);
    }
    let outcome = BatchOutcome {
        entries: committed,
        parent_flushes: None,
    };
    outcome.ensure_valid(entries, MAX_BATCH_BYTES)?;
    Ok(outcome)
}

#[cfg(test)]
#[path = "tests/batch_tests.rs"]
mod tests;
