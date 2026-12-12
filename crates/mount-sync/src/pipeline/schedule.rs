use crate::{Side, progress::ActivePlan};
use firemage_mount_types::{Digest, EntryKind, RelativePath};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    ops::Range,
};

pub(super) const MAX_OPERATIONS: usize = 128;
pub(super) const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) struct Schedule {
    pub(super) suppliers: Vec<Option<Side>>,
    pub(super) windows: Vec<Range<usize>>,
    pub(super) staging_bytes: u64,
}

impl Schedule {
    /// Every capture supplier must remain untouched by every effect in this plan.
    pub(crate) fn new(plan: &ActivePlan) -> io::Result<Option<Self>> {
        let mut links = BTreeSet::new();
        for tree in [
            &plan.source,
            &plan.guest,
            &plan.desired_source,
            &plan.desired_guest,
        ] {
            for (path, entry) in tree {
                if let Some(leader) = &entry.hardlink {
                    links.insert(path.clone());
                    links.insert(leader.clone());
                }
            }
        }
        let mut mutations = [BTreeSet::new(), BTreeSet::new()];
        for operation in &plan.operations {
            mutations[side_index(operation.side)].insert(operation.path.clone());
        }
        let mut suppliers = Vec::with_capacity(plan.operations.len());
        let mut sizes = BTreeMap::<Digest, u64>::new();
        for operation in &plan.operations {
            let Some(desired) = &operation.desired else {
                return Ok(None);
            };
            if links.contains(&operation.path) || desired.hardlink.is_some() {
                return Ok(None);
            }
            match desired.kind {
                EntryKind::Directory if operation.expected.is_none() => suppliers.push(None),
                EntryKind::File { digest, size }
                    if operation.expected.as_ref().is_none_or(|entry| {
                        matches!(entry.kind, EntryKind::File { .. }) && entry.hardlink.is_none()
                    }) =>
                {
                    let side = if plan
                        .source
                        .get(&operation.path)
                        .is_some_and(|entry| entry.kind == desired.kind)
                    {
                        Side::Source
                    } else if plan
                        .guest
                        .get(&operation.path)
                        .is_some_and(|entry| entry.kind == desired.kind)
                    {
                        Side::Guest
                    } else {
                        return Ok(None);
                    };
                    if is_overlapping(&mutations[side_index(side)], &operation.path) {
                        return Ok(None);
                    }
                    if sizes
                        .insert(digest, size)
                        .is_some_and(|prior| prior != size)
                    {
                        return Err(io::Error::other(
                            "mount content digest has conflicting sizes",
                        ));
                    }
                    suppliers.push(Some(side));
                }
                _ => return Ok(None),
            }
        }
        let staging_bytes = sizes.values().try_fold(0u64, |total, size| {
            total
                .checked_add(*size)
                .ok_or_else(|| io::Error::other("mount staging size overflow"))
        })?;
        let mut windows = Vec::new();
        let mut start = 0;
        while start < plan.operations.len() {
            let mut digests = BTreeSet::new();
            let mut bytes = 0u64;
            let mut end = start;
            while end < plan.operations.len() && end - start < MAX_OPERATIONS {
                let file = plan.operations[end].desired.as_ref().and_then(|entry| {
                    if let EntryKind::File { digest, size } = entry.kind {
                        Some((digest, size))
                    } else {
                        None
                    }
                });
                let incoming = file
                    .filter(|(digest, _)| !digests.contains(digest))
                    .map_or(0, |(_, size)| size);
                let next = bytes
                    .checked_add(incoming)
                    .ok_or_else(|| io::Error::other("mount window size overflow"))?;
                if end > start && next > MAX_BYTES {
                    break;
                }
                bytes = next;
                if let Some((digest, _)) = file {
                    digests.insert(digest);
                }
                end += 1;
                if bytes > MAX_BYTES {
                    break;
                }
            }
            windows.push(start..end);
            start = end;
        }
        Ok(Some(Self {
            suppliers,
            windows,
            staging_bytes,
        }))
    }
}

fn side_index(side: Side) -> usize {
    match side {
        Side::Source => 0,
        Side::Guest => 1,
    }
}

fn is_overlapping(paths: &BTreeSet<RelativePath>, path: &RelativePath) -> bool {
    let bytes = path.as_bytes();
    if paths.contains(path)
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| *byte == b'/' && paths.contains(&bytes[..index]))
    {
        return true;
    }
    let mut prefix = bytes.to_vec();
    prefix.push(b'/');
    paths
        .range::<[u8], _>((
            std::ops::Bound::Included(prefix.as_slice()),
            std::ops::Bound::Unbounded,
        ))
        .next()
        .is_some_and(|candidate| candidate.is_descendant_of(path))
}
