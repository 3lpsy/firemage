use crate::{Coordinator, Endpoint};
use firemage_mount_types::{EntryKind, Manifest};
use std::io;

impl Coordinator {
    /// Dependent plans capture every supplier before either endpoint can change.
    pub(crate) fn capture_and_apply(
        &mut self,
        id: &str,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        trees: (&Manifest, &Manifest),
    ) -> io::Result<(Manifest, Manifest)> {
        let context = self
            .operation
            .as_ref()
            .ok_or_else(|| io::Error::other("missing mount operation context"))?
            .clone();
        context.set_phase(firemage_mount_types::SyncPhase::Staging);
        if let Err(error) = self.stage(source, guest, trees) {
            if crate::work_interruption_kind(&error)
                == Some(crate::WorkInterruption::BudgetExhausted)
            {
                self.persist()?;
            }
            if !crate::errors::is_resumable_interruption(&error) && !crate::is_changed(&error) {
                self.clear_staging_pins(id)?;
            }
            self.abandon();
            self.progress.clear()?;
            self.collect_objects()?;
            return Err(error);
        }
        context.set_phase(firemage_mount_types::SyncPhase::Applying);
        self.apply_progress(source, guest)
    }

    pub(crate) fn stage(
        &mut self,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        (s, g): (&Manifest, &Manifest),
    ) -> io::Result<()> {
        self.prepare_staging_pins()?;
        // Keep non-file positions because trailing metadata affects the staging yield boundary.
        let writes: Vec<_> = self
            .progress
            .active()?
            .plan
            .operations
            .iter()
            .enumerate()
            .filter_map(|(index, operation)| operation.desired.is_some().then_some(index))
            .collect();
        if let Some(context) = &self.operation {
            let plan = &self.progress.active()?.plan;
            let blobs: std::collections::BTreeMap<_, _> = writes
                .iter()
                .filter_map(|index| {
                    let entry = plan.operations.get(*index)?.desired.as_ref()?;
                    if let EntryKind::File { size, digest } = entry.kind {
                        Some((digest, size))
                    } else {
                        None
                    }
                })
                .collect();
            context.plan_staging_bytes(blobs.values().try_fold(0u64, |total, size| {
                total
                    .checked_add(*size)
                    .ok_or_else(|| io::Error::other("mount staging size overflow"))
            })?);
        }
        // Metadata normalization and hardlink repairs may write files absent from policy decisions.
        let slice_started = std::time::Instant::now();
        let total = writes.len();
        let mut changed = false;
        let mut accounted = std::collections::BTreeSet::new();
        let mut prepared_bytes = 0u64;
        for (index, operation_index) in writes.iter().enumerate() {
            let operation = &self.progress.active()?.plan.operations[*operation_index];
            let desired = operation
                .desired
                .as_ref()
                .ok_or_else(|| io::Error::other("mount write has no desired entry"))?;
            let EntryKind::File { digest, size } = desired.kind else {
                continue;
            };
            if accounted.contains(&digest) {
                continue;
            }
            let id = &self.progress.active()?.plan.attachment;
            let already_staged = self
                .journal
                .staging
                .get(id)
                .is_some_and(|pins| pins.digests.contains(&digest));
            if already_staged && self.has_content(digest)? {
                self.verify_content(digest, size)?;
                prepared_bytes = prepared_bytes.saturating_add(size);
                if let Some(context) = &self.operation {
                    context.set_staging_ready(prepared_bytes);
                }
                accounted.insert(digest);
                continue;
            }
            let kind = EntryKind::File { digest, size };
            let path = operation.path.clone();
            let (side, result) =
                if let Some(entry) = s.get(&path).filter(|entry| entry.kind == kind) {
                    (crate::Side::Source, self.capture(source, &path, entry))
                } else if let Some(entry) = g.get(&path).filter(|entry| entry.kind == kind) {
                    (crate::Side::Guest, self.capture(guest, &path, entry))
                } else {
                    return Err(io::Error::other("mount planned content has no source"));
                };
            match result {
                Ok(()) => {}
                Err(error) => {
                    if let Some(context) = &self.operation {
                        context.set_staging_ready(prepared_bytes);
                    }
                    if !crate::is_changed(&error) {
                        return Err(error);
                    }
                    changed = true;
                    self.deferred.insert(side, &path);
                    continue;
                }
            };
            prepared_bytes = prepared_bytes.saturating_add(size);
            if let Some(context) = &self.operation {
                context.set_staging_ready(prepared_bytes);
            }
            accounted.insert(digest);
            self.pin_staged(digest)?;
            if !changed
                && index + 1 < total
                && slice_started.elapsed() >= std::time::Duration::from_millis(50)
                && self
                    .operation
                    .as_ref()
                    .is_some_and(|context| context.is_yield_requested())
            {
                self.persist()?;
                return Err(crate::work_interruption(crate::WorkInterruption::Yielded));
            }
        }
        if changed {
            self.deferred.expand(s, g, self.limits.max_entries)?;
            self.persist()?;
            return Err(crate::endpoint_error(
                crate::EndpointErrorKind::Changed,
                "mount changed files deferred before applying the fresh plan",
            ));
        }
        // Revalidate reused objects once when the complete capture barrier is ready.
        for index in &writes {
            let desired = self.progress.active()?.plan.operations[*index]
                .desired
                .as_ref()
                .ok_or_else(|| io::Error::other("mount write has no desired entry"))?;
            if let EntryKind::File { size, digest } = desired.kind {
                self.verify_content(digest, size)?;
            }
        }
        self.persist()
    }

    /// Undoes a transaction that failed before any endpoint mutation.
    pub(crate) fn abandon(&mut self) {
        self.journal.pending = None;
        // If this fails, the persisted intent advances the revision on the next attempt instead.
        let _ = self.persist();
    }
}
