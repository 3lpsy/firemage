use crate::Runtime;
use anyhow::Context;
use firemage_wire::{EgressPolicy, NetworkSpec, VmSpec};
use std::future::Future;

pub(super) struct Change {
    pub row: firemage_orm::vms::Model,
    pub spec: VmSpec,
    pub network: NetworkSpec,
    pub before: Option<EgressPolicy>,
    pub before_valid: bool,
    pub after: Option<EgressPolicy>,
}
impl Runtime {
    pub(super) async fn lock_egress_vms(
        &self,
        rows: &[firemage_orm::vms::Model],
    ) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let mut ids: Vec<_> = rows.iter().map(|row| &row.id).collect();
        ids.sort();
        ids.dedup();
        let mut locks = Vec::new();
        for id in ids {
            locks.push(self.lock(id).await);
        }
        locks
    }
    pub(super) async fn live_change(
        &self,
        row: firemage_orm::vms::Model,
        mut after: Option<EgressPolicy>,
    ) -> anyhow::Result<Option<Change>> {
        self.ensure_no_pending_update(&row.id)?;
        // Lifecycle actions can finish while a shared update waits for VM locks.
        let row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
        let row = self.refresh(row).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if let Some(http) = after.as_mut().and_then(|policy| policy.http.as_mut()) {
            http.port = spec.egress_http_port;
        }
        if let Some(policy) = &after {
            policy.validate()?;
        }
        self.hardware()
            .ensure_hardware_ports(&row.id, after.as_ref())
            .await?;
        if matches!(row.state.as_str(), "defined" | "stopped" | "failed") {
            return Ok(None);
        }
        firemage_errors::ensure_state!(
            matches!(row.state.as_str(), "running" | "paused" | "ready"),
            "VM {} has unknown runtime state; repair it before changing shared egress",
            row.name
        );
        let attachment = spec.network.as_ref().context("missing egress network")?;
        let network: NetworkSpec = serde_json::from_str(
            &firemage_queries::network(&self.db, &row.owner_id, &attachment.network)
                .await?
                .spec,
        )?;
        firemage_errors::ensure_valid!(
            matches!(network.policy, firemage_wire::NetworkPolicy::FiremageOnly),
            "egress requires a Firemage-only network"
        );
        // If old credentials cannot resolve, rollback must leave access blocked.
        let previous = self.effective_egress(&row.owner_id, &spec).await;
        let before_valid = previous.is_ok();
        let before = previous.unwrap_or(None);
        let stored_before = self.configured_egress(&row.owner_id, &spec).await?;
        let adding_http = after.as_ref().is_some_and(|p| p.http.is_some())
            && stored_before.as_ref().is_none_or(|p| p.http.is_none());
        firemage_errors::ensure_state!(
            !adding_http || self.directory(&row.id).join("egress-bootstrap").exists(),
            "VM {} needs stop and prepare once before enabling HTTP egress; its current guest has no proxy bootstrap",
            row.name
        );
        Ok(Some(Change {
            row,
            spec,
            network,
            before,
            before_valid,
            after,
        }))
    }
    pub(super) async fn replace_egress_engine(
        &self,
        changes: &[Change],
        after: bool,
    ) -> anyhow::Result<()> {
        let mut replacements = Vec::new();
        let mut rules = Vec::new();
        let mut listeners = Vec::new();
        for change in changes {
            anyhow::ensure!(
                after || change.before_valid,
                "previous egress authorization unavailable"
            );
            let policy = if after { &change.after } else { &change.before };
            let attachment = change
                .spec
                .network
                .as_ref()
                .context("missing network attachment")?;
            replacements.push(firemage_egress_proxy::Replacement {
                id: change.row.id.clone(),
                identity: change.network.identity(attachment)?,
                policy: policy.clone(),
                secrets: self.egress_secrets(&change.row.owner_id).await?,
                unix_grants: self.resolve_unix_grants(&change.row.owner_id, policy.as_ref())?,
            });
            let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
            listeners.push((
                change.row.id.clone(),
                firemage_runtime_netmon::listeners(&change.network, &ports),
            ));
            rules.push(firemage_network::RulesReplacement {
                routing: self.network_routing()?,
                id: change.row.id.clone(),
                network: change.network.clone(),
                attachment: attachment.clone(),
                ports,
                monitor: self
                    .netmon()
                    .monitor_rules_for_replace(&change.row.id)
                    .await,
            });
        }
        self.egress().await?.replace_many(replacements).await?;
        firemage_network::replace_rules(&rules).await?;
        // A running capture keeps classifying flows; its listener list follows the policy.
        for (id, listeners) in listeners {
            if let Some(capture) = self.netmon().capture(&id) {
                capture.set_listeners(listeners);
            }
        }
        Ok(())
    }
    async fn resume_egress_changes(&self, changes: &[Change]) -> anyhow::Result<()> {
        for change in changes {
            let attachment = change
                .spec
                .network
                .as_ref()
                .context("missing network attachment")?;
            firemage_network::resume(
                &self.network_routing()?,
                &change.row.id,
                &change.network,
                attachment,
            )
            .await?;
        }
        for change in changes {
            let _ = std::fs::remove_file(self.egress_pending(&change.row.id));
            if change
                .row
                .error
                .as_deref()
                .is_some_and(super::recovery::is_egress_error)
            {
                self.set_state(change.row.clone(), &change.row.state, None, change.row.pid)
                    .await?;
            }
        }
        Ok(())
    }
    async fn block_failed_egress(&self, changes: &[Change], error: &anyhow::Error) {
        for change in changes {
            tracing::error!(vm = %change.row.id, log_source = "egress", error = %format_args!("{error:#}"), "egress live update failed; vm isolated");
            let _ = self.mark_egress_pending(&change.row.id);
            if let Ok(routing) = self.network_routing() {
                let _ = firemage_network::suspend(&routing, &change.row.id).await;
            }
            self.unregister_egress(&change.row.id).await;
            let _ = self.set_state(change.row.clone(), &change.row.state, Some(format!("Egress update failed: {error}; retry the policy update or restart Firemage to recover network access")), change.row.pid).await;
        }
    }
    pub(super) async fn apply_egress_changes<T, F>(
        &self,
        changes: Vec<Change>,
        commit: F,
    ) -> anyhow::Result<T>
    where
        F: Future<Output = anyhow::Result<T>>,
    {
        if changes.is_empty() {
            return commit.await;
        }
        for change in &changes {
            self.mark_egress_pending(&change.row.id)?;
            self.credentials()
                .fence_vm_tls_credentials(&change.row.id, &change.after)
                .await;
        }
        let staged = async {
            for change in &changes {
                firemage_network::quiesce(&self.network_routing()?, &change.row.id).await?;
            }
            self.replace_egress_engine(&changes, true).await?;
            commit.await
        }
        .await;
        match staged {
            Ok(result) => {
                for change in &changes {
                    self.credentials().schedule_credentials_refresh(&change.row);
                }
                if let Err(error) = self.resume_egress_changes(&changes).await {
                    self.block_failed_egress(&changes, &error).await;
                    anyhow::bail!("policy saved, but live network activation failed: {error}");
                }
                for change in &changes {
                    let ports = change.after.as_ref().map(EgressPolicy::ports);
                    tracing::info!(vm = %change.row.id, log_source = "egress", ports = ?ports.unwrap_or_default(), "egress policy applied live");
                }
                Ok(result)
            }
            Err(error) => {
                let restored = async {
                    for change in &changes {
                        firemage_network::quiesce(&self.network_routing()?, &change.row.id).await?;
                    }
                    self.replace_egress_engine(&changes, false).await?;
                    for change in &changes {
                        self.credentials().schedule_credentials_refresh(&change.row);
                    }
                    self.resume_egress_changes(&changes).await
                }
                .await;
                match restored {
                    Ok(()) => {
                        for change in &changes {
                            tracing::warn!(vm = %change.row.id, log_source = "egress", error = %format_args!("{error:#}"), "egress live update failed; previous policy restored");
                        }
                    }
                    Err(rollback) => self.block_failed_egress(&changes, &rollback).await,
                }
                Err(error)
            }
        }
    }
}
