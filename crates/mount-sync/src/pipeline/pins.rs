use crate::{Coordinator, progress::Event};
use firemage_mount_types::{Digest, EntryKind};
use std::collections::BTreeSet;

pub(crate) struct ContentPins {
    pub(super) external: BTreeSet<Digest>,
    pub(super) window: BTreeSet<Digest>,
}

impl ContentPins {
    pub(crate) fn is_pinned(&self, digest: &Digest) -> bool {
        self.external.contains(digest) || self.window.contains(digest)
    }
}

impl Coordinator {
    /// Version 3 keeps accepted comparisons without retaining their recovery payloads.
    pub(crate) fn active_content_pins(&self, pinned: &mut BTreeSet<Digest>) {
        let Some(active) = &self.progress.active else {
            return;
        };
        if active.plan.version != 3 {
            for tree in [
                &active.plan.source,
                &active.plan.guest,
                &active.plan.desired_source,
                &active.plan.desired_guest,
            ] {
                pinned.extend(tree.values().filter_map(|entry| {
                    if let EntryKind::File { digest, .. } = entry.kind {
                        Some(digest)
                    } else {
                        None
                    }
                }));
            }
            return;
        }
        let mut unresolved = BTreeSet::new();
        for event in &active.events[..active.durable] {
            match event {
                Event::Intent { index } => {
                    unresolved.insert(*index);
                }
                Event::Accepted { index, .. } | Event::Skipped { index } => {
                    unresolved.remove(index);
                }
            }
        }
        for index in unresolved {
            let operation = &active.plan.operations[index];
            pinned.extend(
                operation
                    .expected
                    .iter()
                    .chain(operation.desired.iter())
                    .chain(
                        operation
                            .supplier
                            .iter()
                            .flat_map(|supplier| supplier.entry.iter()),
                    )
                    .filter_map(|entry| {
                        if let EntryKind::File { digest, .. } = entry.kind {
                            Some(digest)
                        } else {
                            None
                        }
                    }),
            );
        }
    }
}
