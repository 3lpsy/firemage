use firemage_mount_types::{ConflictPolicy, Direction, Entry, EntryKind, Manifest, RelativePath};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Baseline {
    #[serde(default)]
    pub binding_generation: u64,
    #[serde(default)]
    pub revision: u64,
    pub source: Manifest,
    pub guest: Manifest,
    /// The guest tree this baseline describes; another tree is a first attachment.
    #[serde(default)]
    pub guest_identity: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Side {
    Source,
    Guest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub path: RelativePath,
    pub winner: Side,
    pub entry: Option<Entry>,
    pub conflict: bool,
}

fn equal(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.is_content_equal(b),
        _ => false,
    }
}

/// Paths without a decision stay as they are on each side.
/// Absence is a deletion only where the baseline saw the path, so a first attachment never
/// deletes; a one-way direction leaves one-sided additions on the side it does not overwrite.
pub fn reconcile(
    source: &Manifest,
    guest: &Manifest,
    baseline: Option<&Baseline>,
    policy: ConflictPolicy,
    direction: Direction,
) -> Vec<Decision> {
    reconcile_with_facts(source, guest, baseline, None, policy, direction)
}
pub(crate) fn reconcile_with_facts(
    source: &Manifest,
    guest: &Manifest,
    baseline: Option<&Baseline>,
    progress: Option<&crate::progress::OwnerProgress>,
    policy: ConflictPolicy,
    direction: Direction,
) -> Vec<Decision> {
    let mut paths: BTreeSet<_> = source.keys().chain(guest.keys()).cloned().collect();
    if let Some(base) = baseline {
        paths.extend(base.source.keys().chain(base.guest.keys()).cloned());
    }
    if let Some(progress) = progress {
        paths.extend(progress.source.keys().chain(progress.guest.keys()).cloned());
    }
    let changed_source = changed_paths(
        source,
        baseline.map(|b| &b.source),
        progress.map(|p| &p.source),
    );
    let changed_guest = changed_paths(
        guest,
        baseline.map(|b| &b.guest),
        progress.map(|p| &p.guest),
    );
    let mut decisions: Vec<Decision> = Vec::new();
    let mut tree_roots = BTreeMap::new();
    for path in paths {
        let s = source.get(&path);
        let g = guest.get(&path);
        if let Some(winner) = ancestor_winner(&tree_roots, &path) {
            decisions.push(Decision {
                path: path.clone(),
                winner,
                entry: match winner {
                    Side::Source => s,
                    Side::Guest => g,
                }
                .cloned(),
                conflict: true,
            });
            continue;
        }
        if equal(s, g) {
            continue;
        }
        let (source_changed, guest_changed) = (
            changed_source.contains(&path),
            changed_guest.contains(&path),
        );
        if !source_changed && !guest_changed {
            continue;
        }
        let conflict = source_changed && guest_changed;
        let winner = match direction {
            Direction::HostToVm => Side::Source,
            Direction::VmToHost => Side::Guest,
            Direction::Bidirectional => match (source_changed, guest_changed) {
                (true, false) => Side::Source,
                (false, true) => Side::Guest,
                _ => match policy {
                    ConflictPolicy::HostWins => Side::Source,
                    ConflictPolicy::VmWins => Side::Guest,
                },
            },
        };
        // A one-sided addition the direction would erase stays where it is instead.
        let is_addition = match (s, g) {
            (Some(_), None) => !guest_changed,
            (None, Some(_)) => !source_changed,
            _ => false,
        };
        let entry = match winner {
            Side::Source => s,
            Side::Guest => g,
        };
        if is_addition && entry.is_none() {
            continue;
        }
        if conflict && is_tree_conflict(&path, source, guest) {
            tree_roots.insert(path.clone(), winner);
        }
        decisions.push(Decision {
            path,
            winner,
            entry: entry.cloned(),
            conflict,
        });
    }
    decisions
}

fn ancestor_winner(roots: &BTreeMap<RelativePath, Side>, path: &RelativePath) -> Option<Side> {
    if roots.is_empty() {
        return None;
    }
    let bytes = path.as_bytes();
    // Roots arrive in path order, so the deepest strict ancestor is the latest matching root.
    for (end, byte) in bytes.iter().enumerate().rev() {
        if *byte == b'/'
            && let Some(winner) = roots.get(&bytes[..end])
        {
            return Some(*winner);
        }
    }
    None
}

fn is_tree_conflict(path: &RelativePath, source: &Manifest, guest: &Manifest) -> bool {
    match (source.get(path), guest.get(path)) {
        (Some(a), Some(b)) => std::mem::discriminant(&a.kind) != std::mem::discriminant(&b.kind),
        (Some(a), None) | (None, Some(a)) => matches!(a.kind, EntryKind::Directory),
        _ => false,
    }
}
fn changed_paths(
    current: &Manifest,
    baseline: Option<&Manifest>,
    facts: Option<&crate::progress::Facts>,
) -> BTreeSet<RelativePath> {
    let mut changed = BTreeSet::new();
    let paths: BTreeSet<_> = current
        .keys()
        .chain(baseline.into_iter().flat_map(|b| b.keys()))
        .chain(facts.into_iter().flat_map(|facts| facts.keys()))
        .collect();
    for path in paths {
        let prior = facts.and_then(|facts| facts.get(path)).map_or_else(
            || baseline.and_then(|b| b.get(path)),
            |entry| entry.as_ref(),
        );
        if equal(current.get(path), prior) {
            continue;
        }
        changed.insert(path.clone());
        for (index, byte) in path.as_bytes().iter().enumerate() {
            if *byte == b'/' {
                changed.insert(
                    RelativePath::new(path.as_bytes()[..index].to_vec())
                        .expect("validated parent path"),
                );
            }
        }
    }
    changed
}

#[cfg(test)]
#[path = "tests/reconcile_tests.rs"]
mod tests;
