use crate::Runtime;
use firemage_network::HostUnavailable;
use firemage_orm::vms;

/// Which fences the host refuses leave the VMM running instead of stopping it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spare {
    Never,
    /// A fence the routing lock alone refused, after a failure that only met the lock too.
    LockBusy,
    /// Every one: the failure says nothing against the guest, so isolating it would only hurt.
    Always,
}

impl Runtime {
    pub(crate) async fn fence_failed_network_update(&self, rows: &[vms::Model]) {
        for row in rows {
            self.fence_network(row, Spare::Never).await;
        }
    }

    /// Gates and suspends `row`'s network, and stops its VMM when neither step took, unless
    /// `spare` keeps it: then nothing on the host changed, and the VM waits for the next pass.
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "network"))]
    pub(crate) async fn fence_network(&self, row: &vms::Model, spare: Spare) {
        let (gated, suspended) = match self.network_routing() {
            Ok(routing) => (
                firemage_network::quiesce(&routing, &row.id).await,
                firemage_network::suspend(&routing, &row.id).await,
            ),
            Err(error) => (Err(anyhow::anyhow!("{error:#}")), Err(error)),
        };
        let (Err(gate), Err(suspend)) = (&gated, &suspended) else {
            tracing::warn!(
                gated = gated.is_ok(),
                suspended = suspended.is_ok(),
                "network fenced"
            );
            return;
        };
        if is_spared(spare, [gate, suspend]) {
            tracing::error!(vm = %row.id, ?spare, error = %format_args!("{suspend:#}"), "network fence did not take; the VMM keeps running");
            return;
        }
        if let (Some(pid), Some(start)) = (row.pid, &row.process_start) {
            match firemage_runtime_process::stop(pid, start.clone()).await {
                Ok(_) => {
                    tracing::error!(pid, error = %format_args!("{suspend:#}"), "network fence did not take; VMM stopped")
                }
                Err(error) => {
                    tracing::error!(vm = %row.id, %error, "cannot isolate VM after network update failure")
                }
            }
        }
    }
}

/// Whether a fence that failed with `failures` leaves the VMM running.
pub(super) fn is_spared(spare: Spare, failures: [&anyhow::Error; 2]) -> bool {
    match spare {
        Spare::Never => false,
        Spare::Always => true,
        Spare::LockBusy => failures
            .iter()
            .all(|error| HostUnavailable::of(error) == Some(HostUnavailable::Lock)),
    }
}
