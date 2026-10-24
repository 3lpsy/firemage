use crate::{Baseline, Coordinator};
use firemage_mount_types::{Manifest, Revision};
use std::io;

impl Coordinator {
    pub(crate) fn commit(
        &mut self,
        id: &str,
        mut source: Manifest,
        mut guest: Manifest,
        guest_identity: Option<String>,
        revision: Revision,
        previous: Option<&Baseline>,
    ) -> io::Result<()> {
        let mut source_head = source.clone();
        self.preserve_deferred_source_head(&mut source_head);
        self.preserve_deferred_baseline(id, &mut source, &mut guest, guest_identity.as_deref())?;
        crate::validation::validate(&source_head, &self.limits)?;
        crate::validation::validate(&source, &self.limits)?;
        crate::validation::validate(&guest, &self.limits)?;
        let removed_staging = self.journal.staging.remove(id).is_some();
        let is_unchanged = previous.is_some_and(|previous| {
            previous.revision == revision && previous.source == source && previous.guest == guest
        }) && self.journal.source_head == source_head;
        if is_unchanged {
            if removed_staging {
                self.persist()?;
            }
            self.progress.remove_owner(id)?;
            return self.collect_objects();
        }
        self.journal.source_head = source_head;
        // The baseline lands before the journal clears `pending`; recovery then rescans.
        self.baselines.put(
            id,
            Baseline {
                binding_generation: self.generations.get(id).copied().unwrap_or(0),
                revision,
                source,
                guest,
                guest_identity,
            },
        )?;
        #[cfg(feature = "benchmark-faults")]
        crate::benchmark::checkpoint("baseline-durable", None);
        self.persist()?;
        self.progress.remove_owner(id)?;
        self.collect_objects()
    }
}
