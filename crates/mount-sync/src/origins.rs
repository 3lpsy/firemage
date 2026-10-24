use crate::{Coordinator, Decision, Side};
use firemage_mount_types::{Manifest, RelativePath};
use std::collections::BTreeSet;
use std::io;

impl Coordinator {
    /// A conflict with another VM's accepted change is resolved for this VM's version, so
    /// competing VM writes serialize through the source instead of one silently reverting.
    pub(crate) fn prefer_other_vm_changes(
        &self,
        id: &str,
        guest: &Manifest,
        decisions: &mut [Decision],
    ) -> io::Result<()> {
        let mut other_vm_changes = BTreeSet::new();
        for (path, origin) in &self.journal.origins {
            if origin == id {
                continue;
            }
            other_vm_changes.insert(path.clone());
            for (index, byte) in path.as_bytes().iter().enumerate() {
                if *byte == b'/' {
                    other_vm_changes.insert(
                        RelativePath::new(path.as_bytes()[..index].to_vec())
                            .map_err(io::Error::other)?,
                    );
                }
            }
        }
        let roots: BTreeSet<_> = decisions
            .iter()
            .filter(|decision| decision.conflict && other_vm_changes.contains(&decision.path))
            .map(|decision| decision.path.clone())
            .collect();
        for decision in decisions {
            if is_covered(&roots, &decision.path) {
                decision.winner = Side::Guest;
                decision.entry = guest.get(&decision.path).cloned();
            }
        }
        Ok(())
    }
}

fn is_covered(roots: &BTreeSet<RelativePath>, path: &RelativePath) -> bool {
    if roots.is_empty() {
        return false;
    }
    let bytes = path.as_bytes();
    roots.contains(bytes)
        || bytes
            .iter()
            .enumerate()
            .any(|(end, byte)| *byte == b'/' && roots.contains(&bytes[..end]))
}

#[cfg(test)]
#[path = "tests/origins_tests.rs"]
mod tests;
