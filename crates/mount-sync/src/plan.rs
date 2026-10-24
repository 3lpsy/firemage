use crate::Decision;
use firemage_mount_types::{EntryKind, Manifest, RelativePath};
use std::collections::{BTreeMap, BTreeSet};

/// Keep undecided entries on their own side, including accepted metadata mappings.
/// Decisions may replace an ancestor, in which case its old descendants cannot survive.
pub(crate) struct Plan {
    pub source: Manifest,
    pub guest: Manifest,
}

impl Plan {
    pub fn new(source: &Manifest, guest: &Manifest, decisions: &[Decision]) -> Self {
        let mut desired = source.clone();
        for decision in decisions {
            match &decision.entry {
                Some(entry) => desired.insert(decision.path.clone(), entry.clone()),
                None => desired.remove(&decision.path),
            };
        }
        let decided: BTreeSet<&RelativePath> = decisions.iter().map(|d| &d.path).collect();
        let mut guest_desired = desired.clone();
        for path in source.keys() {
            if !guest.contains_key(path) && !decided.contains(path) {
                guest_desired.remove(path);
            }
        }
        for (path, entry) in guest {
            if !decided.contains(path) && is_parent_directory(&guest_desired, path) {
                guest_desired.insert(path.clone(), entry.clone());
            }
        }
        reanchor(&mut desired);
        reanchor(&mut guest_desired);
        align_hardlink_metadata(&mut desired);
        align_hardlink_metadata(&mut guest_desired);
        Self {
            source: desired,
            guest: guest_desired,
        }
    }
}

/// Followers share their final leader's metadata, including that side's accepted mappings.
fn align_hardlink_metadata(manifest: &mut Manifest) {
    let mut leaders = BTreeMap::new();
    for entry in manifest.values() {
        if let Some(path) = &entry.hardlink
            && !leaders.contains_key(path)
            && let Some(leader) = manifest.get(path)
            && leader.hardlink.is_none()
            && matches!(leader.kind, EntryKind::File { .. })
        {
            leaders.insert(path.clone(), (leader.mode, leader.xattrs.clone()));
        }
    }
    for entry in manifest.values_mut() {
        if let Some((mode, xattrs)) = entry.hardlink.as_ref().and_then(|path| leaders.get(path)) {
            entry.mode = *mode;
            entry.xattrs.clone_from(xattrs);
        }
    }
}

/// Followers whose leader a side leaves out (skipped there, or kept on the other side only)
/// regroup under their first member, as surviving links do when a leader is removed.
fn reanchor(manifest: &mut Manifest) {
    let mut orphans = BTreeMap::<RelativePath, Vec<RelativePath>>::new();
    for (path, entry) in manifest.iter() {
        if let Some(leader) = &entry.hardlink
            && !manifest.contains_key(leader)
        {
            orphans
                .entry(leader.clone())
                .or_default()
                .push(path.clone());
        }
    }
    for members in orphans.into_values() {
        for (index, path) in members.iter().enumerate() {
            manifest.get_mut(path).expect("orphaned member").hardlink =
                (index > 0).then(|| members[0].clone());
        }
    }
}

fn is_parent_directory(manifest: &Manifest, path: &RelativePath) -> bool {
    let bytes = path.as_bytes();
    let Some(split) = bytes.iter().rposition(|byte| *byte == b'/') else {
        return true;
    };
    RelativePath::new(bytes[..split].to_vec()).is_ok_and(|parent| {
        manifest
            .get(&parent)
            .is_some_and(|entry| matches!(entry.kind, EntryKind::Directory))
    })
}

#[cfg(test)]
#[path = "tests/plan_tests.rs"]
mod tests;
