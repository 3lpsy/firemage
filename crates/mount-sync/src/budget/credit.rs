use super::{ObservedWork, OperationContext};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::{io, time::Instant};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Credit {
    work: ObservedWork,
    durable_file: bool,
}

impl OperationContext {
    pub(super) fn observe_credit(
        &self,
        key: &str,
        work: ObservedWork,
        apply: Option<(&RelativePath, &Entry)>,
    ) -> io::Result<()> {
        let mut budget = self
            .budget
            .lock()
            .map_err(|_| io::Error::other("mount budget lock failed"))?;
        if budget.clock.is_active() {
            self.ensure_not_cancelled()?;
            budget
                .clock
                .ensure_budget(Instant::now(), budget.allowance()?)?;
        }
        let durable_file = if let Some((path, entry)) = apply {
            entry
                .ensure_valid(path, budget.limits.max_file_bytes)
                .map_err(io::Error::other)?;
            matches!(entry.kind, EntryKind::File { .. }) && entry.hardlink.is_none()
        } else {
            false
        };
        if work.entries > budget.limits.max_entries as u64
            || work.bytes > budget.limits.max_total_bytes
            || key.len() > 256
        {
            return Err(io::Error::other("mount observed work exceeds limits"));
        }
        let key = format!("{}:{key}", self.role);
        let maximum = budget
            .limits
            .max_entries
            .checked_mul(4)
            .and_then(|count| count.checked_add(32))
            .ok_or_else(|| io::Error::other("mount work count overflow"))?;
        if !budget.credit.contains_key(&key) && budget.credit.len() >= maximum {
            return Err(io::Error::other("mount work credit exceeds limits"));
        }
        let old = budget.credit.get(&key).copied().unwrap_or_default();
        let credit = Credit {
            work: ObservedWork {
                entries: old.work.entries.max(work.entries),
                bytes: old.work.bytes.max(work.bytes),
            },
            durable_file: old.durable_file || durable_file,
        };
        let entries = budget
            .total
            .entries
            .checked_add(credit.work.entries - old.work.entries)
            .ok_or_else(|| io::Error::other("mount work overflow"))?;
        let bytes = budget
            .total
            .bytes
            .checked_add(credit.work.bytes - old.work.bytes)
            .ok_or_else(|| io::Error::other("mount work overflow"))?;
        let durable_files = budget
            .durable_files
            .checked_add(u64::from(credit.durable_file && !old.durable_file))
            .ok_or_else(|| io::Error::other("mount work overflow"))?;
        if entries
            > (budget.limits.max_entries as u64)
                .saturating_mul(20)
                .saturating_add(32)
            || bytes > budget.limits.max_total_bytes.saturating_mul(8)
        {
            return Err(io::Error::other("mount aggregate work exceeds limits"));
        }
        budget.total = ObservedWork { entries, bytes };
        budget.durable_files = durable_files;
        budget.credit.insert(key, credit);
        drop(budget);
        self.checkpoint()
    }
}
