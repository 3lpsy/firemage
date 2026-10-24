use super::record::{Phase, Selection};
use serde::Serialize;

#[derive(Clone, Default, Serialize)]
pub struct PhaseTimes {
    pub preflight_ns: u64,
    pub reserve_ns: u64,
    pub prepare_ns: u64,
    pub flush_ns: u64,
    pub publish_ns: u64,
    pub parent_finish_ns: u64,
    pub fallback_ns: u64,
    pub error_parent_ns: u64,
}
impl PhaseTimes {
    fn get_mut(&mut self, phase: Phase) -> &mut u64 {
        match phase {
            Phase::Preflight => &mut self.preflight_ns,
            Phase::Reserve => &mut self.reserve_ns,
            Phase::Prepare => &mut self.prepare_ns,
            Phase::Flush => &mut self.flush_ns,
            Phase::Publish => &mut self.publish_ns,
            Phase::ParentFinish => &mut self.parent_finish_ns,
            Phase::Fallback => &mut self.fallback_ns,
            Phase::ErrorParent => &mut self.error_parent_ns,
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub struct FileFlushes {
    pub calls: u64,
    pub returned_errors: u64,
    pub unwinds: u64,
    pub wall_ns_sum: u64,
}

#[derive(Clone, Default, Serialize)]
pub struct Admissions {
    pub concurrent: u64,
    pub one_file: u64,
    pub busy: u64,
    pub spawn_failed: u64,
}

#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub schema: u32,
    pub started_batches: u64,
    pub finished_batches: u64,
    pub active_batches: u64,
    pub returned_success_batches: u64,
    pub prepared_batches: u64,
    pub single_slot_batches: u64,
    pub declared_batch_sizes: [u64; 32],
    pub batch_wall_ns: u64,
    pub unattributed_wall_ns: u64,
    pub phases: PhaseTimes,
    pub file_flushes: FileFlushes,
    pub admissions: Admissions,
    pub admitted_lanes: [u64; 4],
    pub saturated: bool,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            schema: 2,
            started_batches: 0,
            finished_batches: 0,
            active_batches: 0,
            returned_success_batches: 0,
            prepared_batches: 0,
            single_slot_batches: 0,
            declared_batch_sizes: [0; 32],
            batch_wall_ns: 0,
            unattributed_wall_ns: 0,
            phases: PhaseTimes::default(),
            file_flushes: FileFlushes::default(),
            admissions: Admissions::default(),
            admitted_lanes: [0; 4],
            saturated: false,
        }
    }
}

pub(super) struct Completed {
    pub wall_ns: u64,
    pub phases: [u64; 8],
    pub file_flushes: FileFlushes,
    pub selection: Option<Selection>,
    pub lanes: u8,
    pub path: u8,
    pub success: bool,
    pub saturated: bool,
}
impl Snapshot {
    pub(super) fn begin(&mut self, size: usize) {
        self.saturated |= add(&mut self.started_batches, 1);
        self.saturated |= add(&mut self.active_batches, 1);
        self.saturated |= add(&mut self.declared_batch_sizes[size - 1], 1);
    }
    pub(super) fn finish(&mut self, done: Completed) -> bool {
        let invalid_active = self.active_batches == 0;
        self.saturated |= done.saturated;
        self.saturated |= add(&mut self.finished_batches, 1);
        self.active_batches = self.active_batches.saturating_sub(1);
        self.saturated |= add(&mut self.returned_success_batches, u64::from(done.success));
        self.saturated |= add(&mut self.prepared_batches, u64::from(done.path == 1));
        self.saturated |= add(&mut self.single_slot_batches, u64::from(done.path == 2));
        self.saturated |= add(&mut self.batch_wall_ns, done.wall_ns);
        let mut attributed = 0u64;
        for (phase, elapsed) in Phase::ALL.into_iter().zip(done.phases) {
            self.saturated |= add(self.phases.get_mut(phase), elapsed);
            self.saturated |= add(&mut attributed, elapsed);
        }
        self.saturated |= add(
            &mut self.unattributed_wall_ns,
            done.wall_ns.saturating_sub(attributed),
        );
        for (total, value) in [
            (&mut self.file_flushes.calls, done.file_flushes.calls),
            (
                &mut self.file_flushes.returned_errors,
                done.file_flushes.returned_errors,
            ),
            (&mut self.file_flushes.unwinds, done.file_flushes.unwinds),
            (
                &mut self.file_flushes.wall_ns_sum,
                done.file_flushes.wall_ns_sum,
            ),
        ] {
            self.saturated |= add(total, value);
        }
        if let Some(selection) = done.selection {
            let Some(bucket) = done
                .lanes
                .checked_sub(1)
                .and_then(|index| self.admitted_lanes.get_mut(index as usize))
            else {
                return true;
            };
            self.saturated |= add(bucket, 1);
            let total = match selection {
                Selection::Concurrent => &mut self.admissions.concurrent,
                Selection::OneFile => &mut self.admissions.one_file,
                Selection::Busy => &mut self.admissions.busy,
                Selection::SpawnFailed => &mut self.admissions.spawn_failed,
            };
            self.saturated |= add(total, 1);
        }
        invalid_active
            || (done.selection.is_none() && done.lanes != 0)
            || (!self.saturated && attributed > done.wall_ns)
    }
}

fn add(total: &mut u64, amount: u64) -> bool {
    let overflow = total.checked_add(amount).is_none();
    *total = total.saturating_add(amount);
    overflow
}
