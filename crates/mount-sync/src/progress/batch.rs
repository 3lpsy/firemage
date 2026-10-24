use crate::{BatchEntry, BatchInput, BatchOutcome, Coordinator, Endpoint};
use firemage_mount_types::{Entry, EntryKind};
use std::io::{self, Read};

impl Coordinator {
    pub(super) fn destination_batch(
        &self,
        start: usize,
        end: usize,
    ) -> io::Result<Vec<BatchEntry>> {
        if self
            .operation
            .as_ref()
            .is_some_and(|context| context.is_yield_requested())
        {
            return Ok(Vec::new());
        }
        let active = self.progress.active.as_ref().unwrap();
        let first = &active.plan.operations[start];
        let mut entries = Vec::new();
        for operation in
            &active.plan.operations[start..end.min(start + crate::MAX_BATCH_OPERATIONS)]
        {
            let Some(desired) = operation.desired.as_ref().filter(|entry| {
                matches!(entry.kind, EntryKind::File { .. }) && entry.hardlink.is_none()
            }) else {
                break;
            };
            if operation.expected.is_some()
                || operation.side != first.side
                || crate::batch_parent(&operation.path) != crate::batch_parent(&first.path)
            {
                break;
            }
            entries.push(BatchEntry {
                path: operation.path.clone(),
                desired: desired.clone(),
            });
            if crate::ensure_batch(&entries, self.limits.max_file_bytes).is_err() {
                entries.pop();
                break;
            }
        }
        Ok(entries)
    }

    pub(super) fn apply_destination_batch(
        &self,
        endpoint: &mut dyn Endpoint,
        entries: &[BatchEntry],
    ) -> io::Result<BatchOutcome> {
        crate::ensure_batch(entries, self.limits.max_file_bytes)?;
        let mut input = RecoveryInput {
            coordinator: self,
            entries,
            next: 0,
            transport: !endpoint.is_local(),
        };
        let outcome = endpoint.apply_batch(entries, &mut input)?;
        if input.next != entries.len() {
            return Err(io::Error::other("mount batch did not consume every input"));
        }
        outcome.ensure_valid(entries, self.limits.max_file_bytes)?;
        Ok(outcome)
    }
}

struct RecoveryInput<'a> {
    coordinator: &'a Coordinator,
    entries: &'a [BatchEntry],
    next: usize,
    transport: bool,
}
impl BatchInput for RecoveryInput<'_> {
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        if index != self.next || index >= self.entries.len() {
            return Err(io::Error::other("mount batch input order invalid"));
        }
        let EntryKind::File { size, digest } = self.entries[index].desired.kind else {
            return Err(io::Error::other("mount batch input is not a file"));
        };
        let input = self.coordinator.open_content(digest, size)?;
        // Advancing before the callback prevents retrying a partially consumed input.
        self.next += 1;
        consume(
            &mut self
                .coordinator
                .rate
                .reader(input)
                .with_throttle(self.transport),
        )
    }
}
