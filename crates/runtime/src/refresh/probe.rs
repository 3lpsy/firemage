use crate::Runtime;
use std::time::Duration;

/// A verified live VMM leaves its last proven state only after this many consecutive failed
/// probes that also span this long, so explicit refreshes cannot use up the run in a burst.
pub(super) const PROBE_MISS_LIMIT: u32 = 3;
pub(super) const PROBE_MISS_SPAN: Duration = Duration::from_secs(8);

impl Runtime {
    /// Whether a failed state probe leaves `row` as it is. Only a VMM whose recorded pid and
    /// start time are still alive is held; anything less proven becomes `unknown` at once.
    pub(super) fn is_probe_miss_tolerated(
        &self,
        row: &firemage_orm::vms::Model,
        error: &anyhow::Error,
    ) -> bool {
        let miss = self.vmm_tolerance.probes.record(&row.id);
        let is_verified = row
            .pid
            .zip(row.process_start.as_deref())
            .is_some_and(|(pid, start)| firemage_runtime_process::is_alive(pid, start));
        let is_held = is_verified
            && matches!(row.state.as_str(), "running" | "paused" | "ready")
            && (miss.count < PROBE_MISS_LIMIT || miss.elapsed() < PROBE_MISS_SPAN);
        // A VM already unknown would repeat this line every pass for as long as it stays so.
        if row.state == "unknown" {
            tracing::debug!(vm = %row.id, misses = miss.count, error = %format_args!("{error:#}"), "vmm state probe failed");
        } else {
            tracing::warn!(vm = %row.id, state = %row.state, misses = miss.count, held = is_held, error = %format_args!("{error:#}"), "vmm state probe failed");
        }
        is_held
    }

    pub(super) fn probe_answered(&self, id: &str) {
        if self.vmm_tolerance.probes.clear(id) {
            tracing::info!(vm = %id, "vmm state probe recovered");
        }
    }
}
