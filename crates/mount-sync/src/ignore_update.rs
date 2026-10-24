use crate::{Coordinator, FilterRules};
use firemage_mount_types::MountFilter;
use std::io;

impl Coordinator {
    /// Forget comparisons for excluded paths, never their files. Repeating after a crash is safe.
    pub fn update_ignores(&mut self, patterns: &[String]) -> io::Result<()> {
        self.update_filters(&MountFilter {
            ignore: patterns.to_vec(),
            ..Default::default()
        })
    }
    pub fn update_filters(&mut self, filter: &MountFilter) -> io::Result<()> {
        filter.ensure_valid().map_err(io::Error::other)?;
        let path = self.root.join("filter.json");
        let previous: Option<MountFilter> = crate::storage::read_json(&path, 2 * 128 * 4096)?;
        if previous.as_ref() == Some(filter) {
            return Ok(());
        }
        let previous = match previous {
            Some(previous) => previous,
            None => MountFilter {
                ignore: crate::storage::read_json::<Vec<String>>(
                    &self.root.join("ignore.json"),
                    128 * 4096,
                )?
                .unwrap_or_default(),
                ..Default::default()
            },
        };
        self.settle_progress()?;
        let old = FilterRules::new(&previous.include, &previous.ignore)?;
        let new = FilterRules::new(&filter.include, &filter.ignore)?;
        let visible = |path: &firemage_mount_types::RelativePath| {
            old.is_selected(path) && new.is_selected(path)
        };
        let visible_entry =
            |entry: &firemage_mount_types::Entry| entry.hardlink.as_ref().is_none_or(visible);
        let kept_entry = |path: &firemage_mount_types::RelativePath,
                          entry: &firemage_mount_types::Entry| {
            old.is_visible(path, entry) && new.is_visible(path, entry) && visible_entry(entry)
        };
        let visible_operation = |operation: &crate::progress::Mutation| {
            (visible(&operation.path)
                || operation
                    .expected
                    .as_ref()
                    .or(operation.desired.as_ref())
                    .is_some_and(|entry| kept_entry(&operation.path, entry)))
                && operation.expected.as_ref().is_none_or(visible_entry)
                && operation.desired.as_ref().is_none_or(visible_entry)
                && operation.supplier.as_ref().is_none_or(|supplier| {
                    visible(&supplier.path) && supplier.entry.as_ref().is_none_or(visible_entry)
                })
        };
        let ids: Vec<_> = self.baselines.ids().cloned().collect();
        for id in ids {
            if let Some(mut baseline) = self.baselines.get(&id)? {
                baseline
                    .source
                    .retain(|path, entry| kept_entry(path, entry));
                baseline.guest.retain(|path, entry| kept_entry(path, entry));
                self.baselines.put(&id, baseline)?;
            }
        }
        let ids: Vec<_> = self.progress.owners.keys().cloned().collect();
        for id in ids {
            let mut owner = self.progress.owners[&id].clone();
            owner.source.retain(|path, entry| {
                entry
                    .as_ref()
                    .map_or_else(|| visible(path), |entry| kept_entry(path, entry))
            });
            owner.guest.retain(|path, entry| {
                entry
                    .as_ref()
                    .map_or_else(|| visible(path), |entry| kept_entry(path, entry))
            });
            owner.uncertain_batch.retain(&visible_operation);
            if owner
                .uncertain
                .as_ref()
                .is_some_and(|operation| !visible_operation(operation))
            {
                owner.uncertain = None;
            }
            if !owner.legacy_guest {
                owner.pins = owner
                    .source
                    .values()
                    .chain(owner.guest.values())
                    .filter_map(Option::as_ref)
                    .chain(
                        owner
                            .uncertain
                            .iter()
                            .chain(&owner.uncertain_batch)
                            .flat_map(|operation| {
                                operation.expected.iter().chain(&operation.desired).chain(
                                    operation
                                        .supplier
                                        .iter()
                                        .flat_map(|supplier| &supplier.entry),
                                )
                            }),
                    )
                    .filter_map(|entry| match entry.kind {
                        firemage_mount_types::EntryKind::File { digest, .. } => Some(digest),
                        _ => None,
                    })
                    .collect();
            }
            self.progress.put_owner(owner)?;
        }
        self.journal
            .source_head
            .retain(|path, entry| kept_entry(path, entry));
        self.journal.origins.retain(|path, _| visible(path));
        if let Some(pending) = &mut self.journal.pending {
            pending
                .desired
                .retain(|path, entry| kept_entry(path, entry));
        }
        self.journal.staging.clear();
        self.persist()?;
        crate::storage::write_json(&path, filter, 2 * 128 * 4096)?;
        self.collect_objects()
    }
}
