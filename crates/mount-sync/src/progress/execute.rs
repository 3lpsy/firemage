use super::{ActivePlan, Event, Mutation, tree::MutationTree};
use crate::{Coordinator, Endpoint, Side};
use firemage_mount_types::{Manifest, RelativePath};
use std::{collections::BTreeSet, io, ops::Range, time::Instant};

pub(crate) struct ApplyState {
    source: MutationTree,
    guest: MutationTree,
    kept: BTreeSet<(u8, RelativePath)>,
    started: Instant,
}
impl ApplyState {
    pub(crate) fn new(plan: &ActivePlan) -> Self {
        Self {
            source: MutationTree::with_topology(
                plan.source.clone(),
                plan.source_topology.unwrap_or_default(),
            ),
            guest: MutationTree::new(plan.guest.clone()),
            kept: BTreeSet::new(),
            started: Instant::now(),
        }
    }
    pub(crate) fn finish(self) -> (Manifest, Manifest) {
        (self.source.manifest, self.guest.manifest)
    }
    fn accept(&mut self, operation: &Mutation, event: &Event) {
        if let Event::Accepted { entry, .. } = event {
            match operation.side {
                Side::Source => &mut self.source,
                Side::Guest => &mut self.guest,
            }
            .apply(&operation.path, entry.clone());
        }
    }
}

impl Coordinator {
    pub(crate) fn apply_progress(
        &mut self,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
    ) -> io::Result<(Manifest, Manifest)> {
        let active = self
            .progress
            .active
            .as_ref()
            .ok_or_else(|| io::Error::other("mount active progress missing"))?;
        let count = active.plan.operations.len();
        let mut state = ApplyState::new(&active.plan);
        self.apply_progress_range(source, guest, &mut state, 0..count)?;
        Ok(state.finish())
    }

    /// A window may shorten groups, but every effect retains its durable intent and ordered outcome.
    pub(crate) fn apply_progress_range(
        &mut self,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        state: &mut ApplyState,
        range: Range<usize>,
    ) -> io::Result<()> {
        let result = (|| {
            let mut start = range.start;
            while start < range.end {
                if let Some(context) = &self.operation {
                    context.checkpoint()?;
                }
                let active = self.progress.active.as_ref().unwrap();
                let end = active.groups.end(&active.plan, start).min(range.end);
                for index in start..end {
                    self.progress.append_pending(Event::Intent { index })?;
                }
                self.flush_effects()?;
                let mut index = start;
                while index < end {
                    if let Some(context) = &self.operation {
                        context.checkpoint()?;
                    }
                    let operation =
                        self.progress.active.as_ref().unwrap().plan.operations[index].clone();
                    let endpoint: &mut dyn Endpoint = match operation.side {
                        Side::Source => &mut *source,
                        Side::Guest => &mut *guest,
                    };
                    let batch = self.destination_batch(index, end)?;
                    if batch.len() >= 2 {
                        let outcome = self.apply_destination_batch(endpoint, &batch)?;
                        for entry in outcome.entries {
                            let operation = self.progress.active.as_ref().unwrap().plan.operations
                                [index]
                                .clone();
                            self.record_effect(
                                state,
                                &operation,
                                Event::Accepted {
                                    index,
                                    entry: Some(entry),
                                },
                            )?;
                            index += 1;
                        }
                    } else {
                        let expected_tree = match operation.side {
                            Side::Source => &state.source.manifest,
                            Side::Guest => &state.guest.manifest,
                        };
                        let event = self.apply_effect(
                            endpoint,
                            &operation,
                            index,
                            &mut state.kept,
                            expected_tree,
                        )?;
                        self.record_effect(state, &operation, event)?;
                        index += 1;
                    }
                    if self
                        .operation
                        .as_ref()
                        .is_some_and(|context| context.is_yield_requested())
                        && state.started.elapsed() >= std::time::Duration::from_millis(50)
                        && index < self.progress.active.as_ref().unwrap().plan.operations.len()
                    {
                        return Err(crate::work_interruption(crate::WorkInterruption::Yielded));
                    }
                }
                // The next intent barrier also persists this group's outcomes.
                start = end;
            }
            Ok(())
        })();
        // Errors may follow effects; flush the exact appended prefix before settlement.
        self.flush_effects()?;
        result
    }

    fn record_effect(
        &mut self,
        state: &mut ApplyState,
        operation: &Mutation,
        event: Event,
    ) -> io::Result<()> {
        self.progress.append_pending(event.clone())?;
        state.accept(operation, &event);
        if let Some(context) = &self.operation {
            context.complete_operation();
        }
        Ok(())
    }

    fn flush_effects(&mut self) -> io::Result<()> {
        let accepted = self.progress.active.as_ref().is_some_and(|active| {
            active.events[active.durable..]
                .iter()
                .any(|event| matches!(event, Event::Accepted { .. }))
        });
        self.progress.flush()?;
        if accepted && let Some(context) = &self.operation {
            context.record_first_durable_effect();
        }
        Ok(())
    }
}
