use super::QuarantineCause;
use crate::Runtime;

/// VMs whose repair waits for an incomplete catalog update, so each pass does not log it again.
static DEFERRED: std::sync::LazyLock<firemage_logging::Dedup<String>> =
    std::sync::LazyLock::new(firemage_logging::Dedup::default);

impl Runtime {
    /// Reopens a VM fenced with an unproven cause once a periodic pass has proved the NIC, with
    /// the repair Refresh runs. The caller holds no VM lock, because the catalog locks order
    /// before it; a busy lock or this VM's pending catalog update leaves it for later.
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %id, log_source = "network"))]
    pub async fn heal_proven_quarantine(&self, owner: &str, id: &str) -> anyhow::Result<bool> {
        if !self.vmm_tolerance.take_proven_quarantine(id) {
            return Ok(false);
        }
        let Some(_catalog) = self.try_lock("egress-catalog").await else {
            return Ok(false);
        };
        let Some(_services) = self.try_lock("service-maps").await else {
            return Ok(false);
        };
        let Some(_mounts) = self.try_lock("mount-catalog").await else {
            return Ok(false);
        };
        // Retrying an interrupted catalog update of this VM stays the operator's Refresh.
        let is_updating = self
            .catalog_updates()?
            .iter()
            .any(|update| update.vms.iter().any(|vm| vm.id == id));
        if is_updating {
            if DEFERRED.is_new(&id.to_owned(), "catalog update") {
                tracing::info!(vm = %id, "network quarantine repair waits for a Refresh of an incomplete catalog update");
            }
            return Ok(false);
        }
        DEFERRED.is_cleared(&id.to_owned());
        let unit = firemage_trace_context::Unit::new(
            firemage_trace_context::Operation::WorkerNetworkRecovery,
        )
        .with_vm(id);
        unit.run_result(self.heal_unproven(owner, id)).await
    }

    async fn heal_unproven(&self, owner: &str, id: &str) -> anyhow::Result<bool> {
        let Some(_vm) = self.try_lock(id).await else {
            return Ok(false);
        };
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        if self.quarantine_cause(&row) != Some(QuarantineCause::Unproven) {
            return Ok(false);
        }
        self.recover_locked_vm_egress(row).await?;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let is_healed = !self.is_egress_recovery_pending(&row);
        if is_healed {
            tracing::info!(vm = %id, "vm network quarantine healed after the VMM answered");
        }
        Ok(is_healed)
    }
}
