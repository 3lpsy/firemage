use super::Schedule;
use crate::{Coordinator, Endpoint, Side};
use firemage_mount_types::{Digest, EntryKind};
use std::{collections::BTreeSet, io, ops::Range, time::Instant};

pub(super) struct CaptureState {
    pub ready: BTreeSet<Digest>,
    credited: BTreeSet<Digest>,
    bytes: u64,
    started: Instant,
}
impl Default for CaptureState {
    fn default() -> Self {
        Self {
            ready: BTreeSet::new(),
            credited: BTreeSet::new(),
            bytes: 0,
            started: Instant::now(),
        }
    }
}

impl Coordinator {
    pub(super) fn stage_window(
        &mut self,
        source: &mut dyn Endpoint,
        guest: &mut dyn Endpoint,
        schedule: &Schedule,
        range: Range<usize>,
        state: &mut CaptureState,
    ) -> io::Result<()> {
        let mut changed = false;
        for index in range {
            if let Some(context) = &self.operation {
                context.checkpoint()?;
            }
            let plan = &self.progress.active()?.plan;
            let operation = plan
                .operations
                .get(index)
                .ok_or_else(|| io::Error::other("invalid mount capture index"))?;
            let Some(desired) = &operation.desired else {
                return Err(io::Error::other("mount capture requires a desired entry"));
            };
            let EntryKind::File { digest, size } = desired.kind else {
                continue;
            };
            if state.ready.contains(&digest) {
                continue;
            }
            let side = schedule
                .suppliers
                .get(index)
                .copied()
                .flatten()
                .ok_or_else(|| io::Error::other("missing mount capture supplier"))?;
            let path = operation.path.clone();
            let expected = match side {
                Side::Source => &plan.source,
                Side::Guest => &plan.guest,
            }
            .get(&path)
            .ok_or_else(|| io::Error::other("missing mount capture entry"))?
            .clone();
            let result = if self.has_content(digest)? {
                self.verify_content(digest, size)
            } else {
                let endpoint: &mut dyn Endpoint = match side {
                    Side::Source => &mut *source,
                    Side::Guest => &mut *guest,
                };
                self.capture(endpoint, &path, &expected)
            };
            if let Err(error) = result {
                if !crate::is_changed(&error) {
                    return Err(error);
                }
                self.deferred.insert(side, &path);
                changed = true;
                continue;
            }
            state.ready.insert(digest);
            if state.credited.insert(digest) {
                state.bytes = state
                    .bytes
                    .checked_add(size)
                    .ok_or_else(|| io::Error::other("mount staging credit overflow"))?;
            }
            if let Some(context) = &self.operation {
                context.set_staging_ready(state.bytes);
            }
            if !changed
                && index + 1 < self.progress.active()?.plan.operations.len()
                && state.started.elapsed() >= std::time::Duration::from_millis(50)
                && self
                    .operation
                    .as_ref()
                    .is_some_and(|context| context.is_yield_requested())
            {
                return Err(crate::work_interruption(crate::WorkInterruption::Yielded));
            }
        }
        if changed {
            let plan = &self.progress.active()?.plan;
            self.deferred
                .expand(&plan.source, &plan.guest, self.limits.max_entries)?;
            return Err(crate::changed(
                "mount changed files deferred before applying this capture window",
            ));
        }
        self.flush_content()
    }

    pub(super) fn checkpoint_pipeline_capture(
        &mut self,
        ready: &BTreeSet<Digest>,
    ) -> io::Result<()> {
        for digest in ready {
            self.pin_staged(*digest)?;
        }
        self.persist()
    }
}
