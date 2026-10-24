use crate::plan::Plan;
use crate::skipped::Skipped;
use crate::validation::validate;
use crate::{Coordinator, Endpoint, PendingTransaction, Side};
use firemage_mount_types::{Direction, Revision};
use std::io;

impl Coordinator {
    /// All endpoints and attachment identities are granted by the trusted parent.
    pub fn synchronize(
        &mut self,
        id: &str,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        direction: Direction,
    ) -> io::Result<Revision> {
        if id.is_empty() || id.len() > 128 {
            return Err(io::Error::other("invalid attachment identity"));
        }
        self.deferred = Default::default();
        let context = self
            .operation
            .clone()
            .map_or_else(|| crate::OperationContext::new(&self.limits, None), Ok)?;
        self.operation = Some(context.clone());
        source.set_operation_context(Some(context.scoped("source")));
        guest.set_operation_context(Some(context.scoped("guest")));
        self.rate.set_operation_context(Some(context.clone()));
        let result = (0..3)
            .find_map(|attempt| {
                let result = self.sync_once(id, source, guest, direction);
                if crate::is_changed(
                    result
                        .as_ref()
                        .err()
                        .unwrap_or(&io::Error::other("success")),
                ) && attempt < 2
                {
                    None
                } else {
                    Some(result)
                }
            })
            .unwrap();
        if result
            .as_ref()
            .is_err_and(|error| !crate::errors::is_resumable_interruption(error))
        {
            self.clear_staging_pins(id)?;
            self.collect_objects()?;
        }
        source.set_operation_context(None);
        guest.set_operation_context(None);
        self.rate.set_operation_context(None);
        self.operation = None;
        result
    }
    fn sync_once(
        &mut self,
        id: &str,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        direction: Direction,
    ) -> io::Result<Revision> {
        self.settle_progress()?;
        self.verified.borrow_mut().clear();
        let context = self.operation.as_ref().unwrap().clone();
        context.set_phase(firemage_mount_types::SyncPhase::ScanningSource);
        let mut s = source.scan_with_work(false, &mut |work| {
            context.scoped("source").observe("scan", work)
        })?;
        context.set_phase(firemage_mount_types::SyncPhase::ScanningGuest);
        let mut g = guest.scan_with_work(false, &mut |work| {
            context.scoped("guest").observe("scan", work)
        })?;
        context.set_phase(firemage_mount_types::SyncPhase::Planning);
        validate(&s, &self.limits)?;
        validate(&g, &self.limits)?;
        self.migrate_legacy_pending(id, guest)?;
        self.resolve_uncertain(id, guest.tree_identity())?;
        self.retire_progress(id, guest.tree_identity())?;
        self.deferred
            .observe_scan(source, self.limits.max_entries)?;
        self.deferred.observe_scan(guest, self.limits.max_entries)?;
        let prior_protection = if self.deferred.roots.is_empty() {
            None
        } else {
            self.baselines.get(id)?.filter(|baseline| {
                baseline.guest_identity.as_deref() == guest.tree_identity()
                    && baseline.binding_generation == self.generations_for(id)
            })
        };
        let mut protection_trees = vec![&s, &g, &self.journal.source_head];
        if let Some(prior) = &prior_protection {
            protection_trees.extend([&prior.source, &prior.guest]);
        }
        let owner_trees: Vec<firemage_mount_types::Manifest> = (!self.deferred.roots.is_empty())
            .then(|| self.matching_progress(id, guest.tree_identity()))
            .flatten()
            .into_iter()
            .flat_map(|progress| [&progress.source, &progress.guest])
            .map(|facts| {
                facts
                    .iter()
                    .filter_map(|(path, entry)| {
                        entry.as_ref().map(|entry| (path.clone(), entry.clone()))
                    })
                    .collect()
            })
            .collect();
        protection_trees.extend(owner_trees.iter());
        self.deferred
            .expand_trees(&protection_trees, self.limits.max_entries)?;
        s.retain(|path, _| !self.deferred.covers(path));
        g.retain(|path, _| !self.deferred.covers(path));
        let source_skipped: Vec<_> = source
            .skipped()
            .iter()
            .cloned()
            .chain(self.deferred.roots.iter().cloned())
            .collect();
        let guest_skipped: Vec<_> = guest
            .skipped()
            .iter()
            .cloned()
            .chain(self.deferred.roots.iter().cloned())
            .collect();
        let skipped = Skipped::new(&source_skipped, &guest_skipped);
        self.collect_objects()?;
        let identity = guest.tree_identity().map(str::to_owned);
        // A replaced guest tree (fresh Job disk, tmpfs, rebuilt base) is a first attachment.
        let baseline = self.baselines.get(id)?.filter(|baseline| {
            baseline.guest_identity == identity
                && baseline.binding_generation == self.generations.get(id).copied().unwrap_or(0)
        });
        let direction = if self.journal.expired.remove(id) && direction != Direction::VmToHost {
            Direction::HostToVm
        } else {
            direction
        };
        for path in s
            .keys()
            .chain(self.journal.source_head.keys())
            .filter(|path| !self.deferred.covers(path))
        {
            if s.get(path)
                .zip(self.journal.source_head.get(path))
                .is_none_or(|(a, b)| !a.is_content_equal(b))
            {
                self.journal.origins.remove(path);
            }
        }
        // Commit compares against the stored baseline, so forgetting a skipped path persists.
        let view = baseline.as_ref().map(|baseline| skipped.baseline(baseline));
        let progress = self.matching_progress(id, identity.as_deref());
        let mut decisions = crate::reconcile::reconcile_with_facts(
            &s,
            &g,
            view.as_deref(),
            progress,
            self.policy,
            direction,
        );
        skipped.retain(&mut decisions);
        if direction == Direction::Bidirectional && baseline.is_some() {
            self.prefer_other_vm_changes(id, &g, &mut decisions)?;
        }
        if decisions.is_empty() {
            let revision = self.revision();
            context.set_phase(firemage_mount_types::SyncPhase::Committing);
            self.commit(id, s, g, identity, revision, baseline.as_ref())?;
            context.set_phase(firemage_mount_types::SyncPhase::Complete);
            return Ok(revision);
        }
        let next = self
            .revision()
            .checked_add(1)
            .ok_or_else(|| io::Error::other("mount revision exhausted"))?;
        let mut plan = Plan::new(&s, &g, &decisions);
        validate(&plan.source, &self.limits)?;
        validate(&plan.guest, &self.limits)?;
        self.ensure_deferred_plan(id, &plan.source, &plan.guest, identity.as_deref())?;
        let mut operations = crate::progress::operations(
            Side::Source,
            &s,
            &plan.source,
            &decisions,
            &s,
            &g,
            self.source_topology,
        );
        operations.extend(crate::progress::operations(
            Side::Guest,
            &g,
            &plan.guest,
            &decisions,
            &s,
            &g,
            crate::SourceTopology::Filesystem,
        ));
        let mut shared_source = s.clone();
        self.preserve_deferred_source_head(&mut shared_source);
        self.preserve_deferred_source_head(&mut plan.source);
        validate(&shared_source, &self.limits)?;
        validate(&plan.source, &self.limits)?;
        context.plan_operations(operations.len());
        self.observe_mutation_work(&operations)?;
        let mut active = crate::progress::ActivePlan {
            version: 2,
            source_topology: Some(self.source_topology),
            attachment: id.into(),
            source_identity: self.journal.source_identity.clone(),
            guest_identity: identity.clone(),
            generation: self.generations.get(id).copied().unwrap_or(0),
            epoch: guest.session_epoch(),
            prior_revision: self.revision(),
            revision: next,
            baseline,
            source: shared_source,
            guest: g.clone(),
            desired_source: plan.source,
            desired_guest: plan.guest,
            decisions,
            operations,
        };
        let schedule = crate::pipeline::Schedule::new(&active)?;
        let pending = if schedule.is_some() {
            active.version = 3;
            PendingTransaction::new(next, id, &[])
        } else {
            PendingTransaction::new(next, id, &[&active.desired_source, &active.desired_guest])
        };
        self.progress.start(active)?;
        self.journal.pending = Some(pending);
        self.journal.pending.as_mut().unwrap().progress_digest =
            Some(self.progress.active.as_ref().unwrap().digest);
        self.persist()?;
        #[cfg(feature = "benchmark-faults")]
        crate::benchmark::checkpoint("plan-durable", None);
        let applied = if let Some(schedule) = schedule {
            self.apply_pipeline(source, guest, schedule)
        } else {
            self.capture_and_apply(id, source, guest, (&s, &g))
        };
        let settled = self.settle_progress();
        self.pipeline_pins = None;
        settled?;
        let (source_applied, guest_applied) = match applied {
            Ok(applied) => applied,
            Err(error) => {
                if !crate::errors::is_resumable_interruption(&error) && !crate::is_changed(&error) {
                    self.clear_staging_pins(id)?;
                }
                return Err(error);
            }
        };
        validate(&source_applied, &self.limits)?;
        validate(&guest_applied, &self.limits)?;
        self.journal.revision = next;
        self.journal.pending = None;
        context.set_phase(firemage_mount_types::SyncPhase::Committing);
        self.commit(id, source_applied, guest_applied, identity, next, None)?;
        context.set_phase(firemage_mount_types::SyncPhase::Complete);
        Ok(next)
    }
}
