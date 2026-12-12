mod admission;
mod cause;
mod grace;
mod heal;
mod receipt;
mod unreadable;
use crate::Runtime;
pub(crate) use cause::{QuarantineCause, Unanswered, Unreadable, is_graced};
use firemage_wire::VmSpec;
pub(crate) use receipt::NetworkReceipt;

impl Runtime {
    /// Validate every surviving managed NIC before any recovered listener or capture is published.
    pub async fn recover_network_identities(&self) -> anyhow::Result<()> {
        for row in firemage_queries::vms(&self.db, None).await? {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.network.is_none()
                || spec.socket.is_some()
                || spec.security.mode == firemage_wire::IsolationMode::External
            {
                continue;
            }
            let _vm = self.lock(&row.id).await;
            let row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.network.is_none()
                || spec.socket.is_some()
                || spec.security.mode == firemage_wire::IsolationMode::External
            {
                continue;
            }
            if matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                && row
                    .pid
                    .zip(row.process_start.as_deref())
                    .is_none_or(|(pid, start)| !firemage_runtime_process::is_alive(pid, start))
            {
                if self.ensure_stopped_process(&row).await.is_ok()
                    && let Err(error) = self.netmon().teardown_network(&row.id).await
                {
                    tracing::warn!(vm = %row.id, error = %format_args!("{error:#}"), "stopped network cleanup incomplete");
                }
                continue;
            }
            if let Err(error) = self.ensure_recovered_network_identity(&row).await {
                self.quarantine_network(&row, &error).await?;
            }
        }
        #[cfg(test)]
        if self.routing_admission_fixture {
            return Ok(());
        }
        let rows = firemage_queries::vms(&self.db, None).await?;
        let routing = self.network_routing()?;
        let owned = firemage_network::owned_network_ids(&routing).await?;
        if owned.is_empty()
            && !rows.iter().any(|row| {
                serde_json::from_str::<VmSpec>(&row.spec).is_ok_and(|spec| {
                    spec.network.is_some()
                        && spec.socket.is_none()
                        && spec.security.mode != firemage_wire::IsolationMode::External
                })
            })
        {
            return Ok(());
        }
        for id in owned {
            if rows.iter().any(|row| row.id == id) {
                continue;
            }
            let outcome = match self.owned_orphan_process(&id).await {
                Ok(Some(_)) => firemage_network::recover_orphan(&routing, &id).await,
                Ok(None) => Err(anyhow::anyhow!(
                    "owned orphan has ambiguous process liveness; retain its network"
                )),
                Err(error) => Err(error),
            };
            if let Err(error) = outcome {
                let _ = firemage_network::suspend(&routing, &id).await;
                self.unregister_egress(&id).await;
                tracing::warn!(vm = %id, error = %format_args!("{error:#}"), "orphan network requires explicit disposal");
            }
        }
        if let Err(error) = firemage_network::cleanup_shared(&routing).await {
            tracing::warn!(error = %format_args!("{error:#}"), "shared routing cleanup incomplete");
        }
        Ok(())
    }

    pub(crate) async fn ensure_runtime_network_identity(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if let Some(attachment) = &spec.network {
            let network =
                firemage_queries::network(&self.db, &row.owner_id, &attachment.network).await?;
            let network: firemage_wire::NetworkSpec = serde_json::from_str(&network.spec)?;
            firemage_network::ensure_host_targets(&network).await?;
            self.ensure_network_address_available(&row.owner_id, attachment, Some(&row.id))
                .await?;
            let others = firemage_queries::vms(&self.db, None).await?;
            crate::network::ensure_unique_host_names(
                &row.id,
                others.iter().map(|other| other.id.as_str()),
            )?;
        }
        Ok(())
    }

    /// Fences the VM's network and records why, so only an unproven cause may heal itself.
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "network"))]
    pub(crate) async fn quarantine_network(
        &self,
        row: &firemage_orm::vms::Model,
        error: &anyhow::Error,
    ) -> anyhow::Result<()> {
        self.forget_network_receipt(&row.id).await;
        self.vmm_tolerance.admissions.clear(&row.id);
        let cause = self.next_quarantine_cause(row, error);
        tracing::error!(vm = %row.id, ?cause, error = %format_args!("{error:#}"), "vm quarantined: network recovery failed");
        let marker = self.mark_egress_pending_as(&row.id, cause.marker());
        self.fence_network(row, cause::spare(error)).await;
        self.services_vm_network_stopped(&row.id).await;
        self.unregister_egress(&row.id).await;
        self.netmon().stop_capture(&row.id).await;
        let mut message = cause.message(error);
        if marker.is_err() {
            message.push_str(" The recovery marker could not be saved.");
        }
        self.set_state(row.clone(), &row.state, Some(message), row.pid)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
