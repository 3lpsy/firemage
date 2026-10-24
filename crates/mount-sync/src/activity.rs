use crate::OperationContext;
use firemage_mount_types::{SyncActivity, SyncPhase};
use std::{io, time::Instant};

pub(crate) struct Activity {
    started: Instant,
    phase_started: Instant,
    snapshot: SyncActivity,
    needs_ack: bool,
    manual_staging_credit: bool,
}
impl Default for Activity {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            phase_started: Instant::now(),
            snapshot: SyncActivity::default(),
            needs_ack: false,
            manual_staging_credit: false,
        }
    }
}
impl OperationContext {
    pub fn record_destination_batch(&self, operations: usize, parent_flushes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            let metrics = &mut activity.snapshot.metrics;
            metrics.destination_batch_operations = metrics
                .destination_batch_operations
                .saturating_add(operations as u64);
            metrics.destination_batch_parent_flushes = metrics
                .destination_batch_parent_flushes
                .saturating_add(parent_flushes);
        }
    }
    pub fn record_first_durable_effect(&self) {
        if let Ok(mut activity) = self.activity.lock() {
            let elapsed = nanos(activity.started.elapsed());
            activity
                .snapshot
                .metrics
                .first_durable_effect_ns
                .get_or_insert(elapsed);
        }
    }
    pub fn record_recovery_pack(&self, members: usize) {
        if let Ok(mut activity) = self.activity.lock() {
            let metrics = &mut activity.snapshot.metrics;
            metrics.recovery_packs_created = metrics.recovery_packs_created.saturating_add(1);
            metrics.recovery_pack_members =
                metrics.recovery_pack_members.saturating_add(members as u64);
        }
    }
    pub fn record_recovery_pack_flush(&self) {
        if let Ok(mut activity) = self.activity.lock() {
            let count = &mut activity.snapshot.metrics.recovery_pack_file_flushes;
            *count = count.saturating_add(1);
        }
    }
    pub fn record_recovery_pack_evacuation(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            let count = &mut activity.snapshot.metrics.recovery_pack_evacuated_bytes;
            *count = count.saturating_add(bytes);
        }
    }
    pub fn set_recovery_store_bytes(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.metrics.recovery_store_bytes = bytes;
        }
    }
    pub fn set_phase(&self, phase: SyncPhase) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.finish_phase();
            activity.snapshot.phase = if phase == SyncPhase::Complete && activity.needs_ack {
                SyncPhase::Committing
            } else {
                phase
            };
        }
    }
    pub fn record_transport(&self, bytes: u64, wait: std::time::Duration) {
        if let Ok(mut activity) = self.activity.lock() {
            let metrics = &mut activity.snapshot.metrics;
            metrics.transport_bytes = metrics.transport_bytes.saturating_add(bytes);
            metrics.throttle_ns = metrics.throttle_ns.saturating_add(nanos(wait));
        }
    }
    pub fn record_recovery_verification(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            let count = &mut activity.snapshot.metrics.recovery_bytes_verified;
            *count = count.saturating_add(bytes);
        }
    }
    pub fn plan_staging_bytes(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.metrics.staging_bytes_total = bytes;
            activity.snapshot.metrics.staging_bytes_ready = 0;
            activity.manual_staging_credit = false;
        }
    }
    pub fn plan_pipeline_staging_bytes(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.metrics.staging_bytes_total = bytes;
            activity.snapshot.metrics.staging_bytes_ready = 0;
            activity.manual_staging_credit = true;
        }
    }
    pub fn set_staging_ready(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.metrics.staging_bytes_ready = bytes;
        }
    }
    pub fn record_object_barrier(&self) {
        if let Ok(mut activity) = self.activity.lock() {
            let count = &mut activity.snapshot.metrics.object_directory_flushes;
            *count = count.saturating_add(1);
        }
    }
    pub fn require_completion_ack(&self, required: bool) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.needs_ack = required;
        }
    }
    pub fn record_scan(&self, entries: u64, bytes_hashed: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.entries_scanned =
                activity.snapshot.entries_scanned.saturating_add(entries);
            activity.snapshot.bytes_hashed =
                activity.snapshot.bytes_hashed.saturating_add(bytes_hashed);
        }
    }
    pub fn record_payload(&self, bytes: u64) {
        if let Ok(mut activity) = self.activity.lock() {
            if activity.snapshot.phase == SyncPhase::Staging && !activity.manual_staging_credit {
                let ready = &mut activity.snapshot.metrics.staging_bytes_ready;
                *ready = ready.saturating_add(bytes);
            }
            let counter = match activity.snapshot.phase {
                SyncPhase::Staging => &mut activity.snapshot.bytes_staged,
                SyncPhase::Applying => &mut activity.snapshot.bytes_transferred,
                _ => return,
            };
            *counter = counter.saturating_add(bytes);
        }
    }
    pub fn plan_operations(&self, total: usize) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.operations_total = Some(total as u64);
            activity.snapshot.operations_completed = 0;
        }
    }
    pub fn complete_operation(&self) {
        if let Ok(mut activity) = self.activity.lock() {
            activity.snapshot.operations_completed =
                activity.snapshot.operations_completed.saturating_add(1);
        }
    }
    pub fn activity(&self) -> io::Result<SyncActivity> {
        let mut snapshot = {
            let mut activity = self
                .activity
                .lock()
                .map_err(|_| io::Error::other("mount activity lock failed"))?;
            activity.finish_phase();
            let mut snapshot = activity.snapshot.clone();
            snapshot.elapsed_ms =
                activity.started.elapsed().as_millis().min(u64::MAX as u128) as u64;
            snapshot
        };
        snapshot.budget_remaining_ms = self
            .deadline()?
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u64::MAX as u128) as u64;
        Ok(snapshot)
    }
}

impl Activity {
    fn finish_phase(&mut self) {
        let now = Instant::now();
        if self.snapshot.phase != SyncPhase::Complete {
            let elapsed = self
                .snapshot
                .metrics
                .phase_ns
                .entry(self.snapshot.phase)
                .or_default();
            *elapsed = elapsed.saturating_add(nanos(now.duration_since(self.phase_started)));
        }
        self.phase_started = now;
    }
}

fn nanos(duration: std::time::Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}

#[cfg(test)]
#[path = "tests/activity_tests.rs"]
mod tests;
