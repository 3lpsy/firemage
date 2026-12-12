use super::QuarantineCause;
use crate::Runtime;
use std::time::Duration;

/// A graced admission failure fences on the third consecutive periodic pass, or on the first one
/// this long after the run began. The fence is decided in a pass; no timer closes it between.
pub(super) const ADMISSION_MISS_LIMIT: u32 = 3;
pub(super) const ADMISSION_MISS_SPAN: Duration = Duration::from_secs(30);

impl Runtime {
    /// Whether a failed periodic admission keeps the last proven network for now: only a failure
    /// `is_graced` admits, and never on a VM already quarantined.
    pub(crate) fn is_admission_grace_open(
        &self,
        row: &firemage_orm::vms::Model,
        error: &anyhow::Error,
    ) -> bool {
        if !super::is_graced(error) || self.is_egress_recovery_pending(row) {
            return false;
        }
        let miss = self.vmm_tolerance.admissions.record(&row.id);
        let is_open = miss.count < ADMISSION_MISS_LIMIT && miss.elapsed() < ADMISSION_MISS_SPAN;
        tracing::warn!(vm = %row.id, misses = miss.count, grace = is_open, error = %format_args!("{error:#}"), "network admission unproven");
        is_open
    }

    /// Ends the run of graced failures; a periodic proof also offers an unproven quarantine
    /// to the repair that follows the pass.
    pub(crate) fn network_admission_proved(&self, row: &firemage_orm::vms::Model, periodic: bool) {
        if self.vmm_tolerance.admissions.clear(&row.id) {
            tracing::info!(vm = %row.id, "network admission proven again");
        }
        if periodic && self.quarantine_cause(row) == Some(QuarantineCause::Unproven) {
            self.vmm_tolerance.note_proven_quarantine(&row.id);
        }
    }
}
