use crate::Runtime;
use anyhow::Context;
use firemage_wire::{EgressPolicy, NetworkPolicy, NetworkSpec, VmSpec};
use std::sync::Arc;

impl Runtime {
    pub(crate) fn is_egress_recovery_pending(&self, row: &firemage_orm::vms::Model) -> bool {
        self.egress_pending(&row.id).exists() || row.error.as_deref().is_some_and(is_egress_error)
    }

    pub async fn recover_egress(&self) -> anyhow::Result<()> {
        self.recover_network_identities().await?;
        for row in firemage_queries::vms(&self.db, None).await? {
            // One VM's failure stays with that VM: a failed network proof has fenced it already.
            if let Err(error) = self.recover_vm_egress(&row.owner_id, &row.id).await {
                tracing::error!(vm = %row.id, error = %format_args!("{error:#}"), "egress recovery failed");
            }
        }
        Ok(())
    }

    pub(crate) async fn recover_vm_egress(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        self.recover_locked_vm_egress(row).await
    }

    /// Admits or repairs the network of the current `row`, whose VM lock the caller holds.
    pub(crate) async fn recover_locked_vm_egress(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        use tracing::Instrument;
        // Boxed rather than `#[instrument]`, which copies this large body through two frames.
        let span = firemage_vm_log_layer::vm_span!(row.id, Egress);
        Box::pin(self.recover_locked_vm_egress_inner(row))
            .instrument(span)
            .await
    }

    async fn recover_locked_vm_egress_inner(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        // Lifecycle intent takes precedence over admitting or observing a pending network repair.
        if matches!(row.state.as_str(), "starting" | "stopping")
            || self.is_start_pending(&row).await?
        {
            self.refresh(row).await?;
            return Ok(());
        }
        if matches!(row.state.as_str(), "defined" | "stopped" | "failed") {
            let _ = std::fs::remove_file(self.egress_pending(&row.id));
            return Ok(());
        }
        let pending = self.is_egress_recovery_pending(&row);
        let admission = if pending {
            self.ensure_pending_network_repair(&row).await
        } else {
            self.ensure_recovered_network_identity(&row).await
        };
        if let Err(error) = admission {
            return self.quarantine_network(&row, &error).await;
        }
        let row = if pending {
            self.observe_pending_network_repair(row).await?
        } else {
            self.refresh(row).await?
        };
        if row.state == "stopped" {
            return Ok(());
        }
        if let Err(error) = self.recover_egress_state(&row, pending).await {
            self.quarantine_network(&row, &error).await?;
        }
        Ok(())
    }

    // Explicit pending repair observes the VMM while keeping its proved traffic gate closed.
    async fn observe_pending_network_repair(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        let fc = firemage_firecracker::Firecracker::new(std::path::Path::new(&row.socket))?;
        let state = fc.state().await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.security.mode == firemage_wire::IsolationMode::Jailed {
            self.ensure_jail_process(&row, state != "Not started")
                .await?;
        }
        let state = match state.as_str() {
            "Running" => "running",
            "Paused" => "paused",
            "Not started" => "ready",
            _ => anyhow::bail!("pending repair has an unverified VMM state"),
        };
        let (pid, error) = (row.pid, row.error.clone());
        self.set_state(row, state, error, pid).await
    }

    async fn recover_egress_state(
        &self,
        row: &firemage_orm::vms::Model,
        pending: bool,
    ) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        // Nothing is published then, and the caller has just proved the NIC under this lock.
        if !pending
            && ((spec.egress.is_none() && spec.egress_policies.is_empty())
                || self.is_egress_active(&row.id).await)
        {
            return Ok(());
        }
        if pending {
            self.ensure_pending_network_repair(row).await?;
        } else {
            self.ensure_recovered_network_identity(row).await?;
        }
        firemage_errors::ensure_state!(
            matches!(row.state.as_str(), "running" | "paused" | "ready"),
            "cannot recover egress for an unverified VM process"
        );
        let attachment = spec
            .network
            .as_ref()
            .context("missing recovered egress network")?;
        let network: NetworkSpec = serde_json::from_str(
            &firemage_queries::network(&self.db, &row.owner_id, &attachment.network)
                .await?
                .spec,
        )?;
        if pending {
            firemage_network::quiesce(&self.network_routing()?, &row.id).await?;
        }
        self.restore_egress_registration(row, &spec, &network)
            .await?;
        if pending {
            let policy = self.effective_egress(&row.owner_id, &spec).await?;
            firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                routing: self.network_routing()?,
                id: row.id.clone(),
                network: network.clone(),
                attachment: attachment.clone(),
                ports: policy.as_ref().map(EgressPolicy::ports).unwrap_or_default(),
                monitor: self.netmon().monitor_rules_for_replace(&row.id).await,
            }])
            .await?;
            firemage_network::resume(&self.network_routing()?, &row.id, &network, attachment)
                .await?;
            if let Err(error) = std::fs::remove_file(self.egress_pending(&row.id))
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error.into());
            }
            if row.error.as_deref().is_some_and(is_egress_error) {
                self.set_state(row.clone(), &row.state, None, row.pid)
                    .await?;
            }
            let current = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
            // The quarantine stopped the capture, so the reopened network resumes it.
            if self.netmon().capture(&row.id).is_none()
                && let Err(error) = self.netmon().recover_capture(&current).await
            {
                tracing::warn!(vm = %row.id, "network capture recovery failed: {error}");
            }
            self.services_vm_started(&current).await?;
            tracing::info!("network repaired; egress restored");
        }
        Ok(())
    }

    // Recovery can encounter broker-only state created while refreshing a surviving VM.
    async fn restore_egress_registration(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        network: &NetworkSpec,
    ) -> anyhow::Result<()> {
        let policy = self.effective_egress(&row.owner_id, spec).await?;
        if policy.is_none() && self.egress.get().is_none() {
            return Ok(());
        }
        self.hardware()
            .ensure_hardware_ports(&row.id, policy.as_ref())
            .await?;
        anyhow::ensure!(
            policy.is_none() || matches!(network.policy, NetworkPolicy::FiremageOnly),
            "egress requires a Firemage-only network"
        );
        let attachment = spec.network.as_ref().context("missing egress network")?;
        let unix_grants = self.resolve_unix_grants(&row.owner_id, policy.as_ref())?;
        self.egress()
            .await?
            .replace_many(vec![firemage_egress_proxy::Replacement {
                id: row.id.clone(),
                identity: network.identity(attachment)?,
                policy,
                secrets: Arc::new(self.secrets().await?.scoped(row.owner_id.clone())),
                unix_grants,
            }])
            .await
    }
}

pub(super) fn is_egress_error(message: &str) -> bool {
    message.starts_with("Egress update failed")
        || message.starts_with("VM egress recovery failed")
        || message.starts_with("VM network recovery failed")
}

#[cfg(test)]
mod tests;
