use crate::{Baseline, Decision};
use firemage_mount_types::{Manifest, RelativePath};
use std::borrow::Cow;
use std::collections::BTreeSet;

/// Paths each side's scan found but cannot synchronize. Neither side is written or pruned at
/// or below one, and its own side's baseline forgets it, so a socket that replaces a synced
/// file is never read as a deletion, and removing it later is not one either.
pub(crate) struct Skipped {
    source: BTreeSet<Vec<u8>>,
    guest: BTreeSet<Vec<u8>>,
}

impl Skipped {
    pub fn new(source: &[RelativePath], guest: &[RelativePath]) -> Self {
        let bytes = |paths: &[RelativePath]| paths.iter().map(|p| p.as_bytes().to_vec()).collect();
        Self {
            source: bytes(source),
            guest: bytes(guest),
        }
    }

    /// The baseline to reconcile against: each side without entries at or below its skips.
    pub fn baseline<'a>(&self, baseline: &'a Baseline) -> Cow<'a, Baseline> {
        let is_masked = |manifest: &Manifest, skipped: &BTreeSet<Vec<u8>>| {
            manifest.keys().any(|path| is_covered(skipped, path))
        };
        if !is_masked(&baseline.source, &self.source) && !is_masked(&baseline.guest, &self.guest) {
            return Cow::Borrowed(baseline);
        }
        let mut view = baseline.clone();
        view.source
            .retain(|path, _| !is_covered(&self.source, path));
        view.guest.retain(|path, _| !is_covered(&self.guest, path));
        Cow::Owned(view)
    }

    /// Drops decisions at or below a path either side skipped.
    pub fn retain(&self, decisions: &mut Vec<Decision>) {
        decisions.retain(|decision| {
            !is_covered(&self.source, &decision.path) && !is_covered(&self.guest, &decision.path)
        });
    }
}

fn is_covered(skipped: &BTreeSet<Vec<u8>>, path: &RelativePath) -> bool {
    if skipped.is_empty() {
        return false;
    }
    let bytes = path.as_bytes();
    skipped.contains(bytes)
        || (bytes.iter().enumerate())
            .any(|(index, byte)| *byte == b'/' && skipped.contains(&bytes[..index]))
}
