use super::types::*;
use crate::{Decision, Side};
use firemage_mount_types::{EntryKind, Manifest, RelativePath};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn operations(
    side: Side,
    current: &Manifest,
    desired: &Manifest,
    decisions: &[Decision],
    source: &Manifest,
    guest: &Manifest,
    topology: crate::SourceTopology,
) -> std::io::Result<Vec<Mutation>> {
    let winners: BTreeMap<_, _> = decisions
        .iter()
        .map(|decision| (&decision.path, decision.winner))
        .collect();
    let mut removals: Vec<_> = current
        .iter()
        .filter(|(path, old)| {
            desired.get(*path).is_none_or(|new| {
                std::mem::discriminant(&new.kind) != std::mem::discriminant(&old.kind)
            })
        })
        .collect();
    removals.sort_by_key(|(path, entry)| {
        (
            matches!(entry.kind, EntryKind::Directory),
            entry.hardlink.is_none(),
            std::cmp::Reverse(path.depth()),
        )
    });
    let mut simulated = super::tree::MutationTree::with_topology(current.clone(), topology);
    let mut result = Vec::new();
    for (path, _) in removals {
        let expected = simulated.manifest.get(path).cloned();
        let supplier = desired
            .get(path)
            .is_none()
            .then(|| supplier(path, &winners, source, guest, side))
            .flatten();
        result.push(Mutation {
            side,
            path: path.clone(),
            expected,
            desired: None,
            supplier,
        });
        simulated.apply(path, None)?;
    }
    let mut force = BTreeSet::new();
    for (path, entry) in desired {
        // Rewrite stale object references even when a missing leader makes scans hide them.
        if topology == crate::SourceTopology::Objects
            && current
                .get(path)
                .is_some_and(|old| old.hardlink != entry.hardlink)
        {
            force.insert(entry.hardlink.as_ref().unwrap_or(path).clone());
        }
        if let Some(leader) = &entry.hardlink
            && (simulated
                .manifest
                .get(path)
                .is_none_or(|old| !old.is_content_equal(entry))
                || simulated
                    .manifest
                    .get(leader)
                    .zip(desired.get(leader))
                    .is_none_or(|(old, new)| !old.is_content_equal(new)))
        {
            force.insert(leader.clone());
        }
    }
    let mut entries: Vec<_> = desired.iter().collect();
    entries.sort_by_key(|(path, entry)| {
        (
            if matches!(entry.kind, EntryKind::Directory) {
                0
            } else if entry.hardlink.is_none() {
                1
            } else {
                2
            },
            path.depth(),
        )
    });
    for (path, entry) in entries {
        let expected = simulated.manifest.get(path);
        if expected.is_some_and(|old| old.is_content_equal(entry))
            && !force.contains(path)
            && !entry
                .hardlink
                .as_ref()
                .is_some_and(|leader| force.contains(leader))
        {
            continue;
        }
        result.push(Mutation {
            side,
            path: path.clone(),
            expected: expected.cloned(),
            desired: Some(entry.clone()),
            supplier: supplier(path, &winners, source, guest, side),
        });
        simulated.apply(path, Some(entry.clone()))?;
    }
    Ok(result)
}
fn supplier(
    path: &RelativePath,
    winners: &BTreeMap<&RelativePath, Side>,
    source: &Manifest,
    guest: &Manifest,
    fallback: Side,
) -> Option<Observation> {
    let side = winners.get(path).copied().unwrap_or(fallback);
    Some(Observation {
        side,
        path: path.clone(),
        entry: match side {
            Side::Source => source,
            Side::Guest => guest,
        }
        .get(path)
        .cloned(),
    })
}
pub(crate) fn differences(before: &Manifest, after: &Manifest) -> Facts {
    before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .map(|path| (path.clone(), after.get(path).cloned()))
        .collect()
}
