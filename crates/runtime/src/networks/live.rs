use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::{Network, NetworkPolicy, NetworkSpec, VmSpec};
use sha2::{Digest, Sha256};

pub(super) fn revision(spec: &NetworkSpec) -> anyhow::Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&serde_json::to_value(spec)?)?)
    ))
}

impl Runtime {
    pub(super) async fn replace_network(
        &self,
        owner: &str,
        name: &str,
        spec: NetworkSpec,
    ) -> anyhow::Result<Network> {
        spec.validate()?;
        firemage_network::ensure_host_targets(&spec).await?;
        let _catalog = self.lock("egress-catalog").await;
        let row = firemage_queries::network(&self.db, owner, name).await?;
        anyhow::ensure!(
            !self
                .catalog_updates()?
                .iter()
                .any(|update| update.kind == "network" && update.resource == row.id),
            "Network has an incomplete live update; Refresh an affected VM first"
        );
        let previous: NetworkSpec = serde_json::from_str(&row.spec)?;
        firemage_wire::ensure_alias_change("network name", &spec.name, Some(&previous.name))?;
        let policy_changed =
            serde_json::to_value(&previous.policy)? != serde_json::to_value(&spec.policy)?;
        let mut rows = Vec::new();
        for vm in firemage_queries::vms(&self.db, Some(owner)).await? {
            let vm_spec: VmSpec = serde_json::from_str(&vm.spec)?;
            if vm_spec
                .network
                .is_some_and(|network| network.network == row.id)
            {
                rows.push(vm);
            }
        }
        rows.sort_by(|left, right| left.id.cmp(&right.id));
        let mut locks = Vec::new();
        for vm in &rows {
            locks.push(self.lock(&vm.id).await);
        }
        let mut active = Vec::new();
        for vm in rows {
            if !policy_changed {
                continue;
            }
            self.ensure_no_pending_update(&vm.id)?;
            let vm = self
                .refresh(firemage_queries::vm(&self.db, owner, &vm.id).await?)
                .await?;
            let vm_spec: VmSpec = serde_json::from_str(&vm.spec)?;
            self.ensure_network_policy_compatible(&spec, &vm_spec, owner)
                .await?;
            if !matches!(vm.state.as_str(), "defined" | "stopped" | "failed") {
                anyhow::ensure!(
                    matches!(vm.state.as_str(), "running" | "paused" | "ready")
                        && vm_spec.socket.is_none(),
                    "VM {} needs a verified managed network before live policy changes",
                    vm.name
                );
                ensure_identity(&vm).await?;
                active.push(vm);
            }
        }
        let _network = self.lock("networks").await;
        if !previous.is_same_topology(&spec) {
            self.ensure_gateway_unassigned(&spec).await?;
            self.ensure_network_unused(owner, &row.id).await?;
        }
        let id = row.id.clone();
        if active.is_empty() || !policy_changed {
            firemage_queries::update_network(&self.db, row, serde_json::to_string(&spec)?).await?;
            return Ok(Network { id, spec });
        }
        let mut update = self.begin_catalog_update(
            "network",
            &id,
            owner,
            revision(&previous)?,
            revision(&spec)?,
            &active,
        )?;
        let mut committed = false;
        let result = async {
            for vm in &active {
                firemage_network::quiesce(&self.network_routing()?, &vm.id).await?;
            }
            firemage_queries::update_network(&self.db, row, serde_json::to_string(&spec)?).await?;
            committed = true;
            self.apply_network_rules(&active, &spec).await?;
            self.finish_catalog_update(&update)
        }
        .await;
        if let Err(error) = result {
            self.fence_failed_network_update(&active).await;
            update.error = Some(error.to_string());
            self.save_catalog_update(&update)?;
            anyhow::bail!(
                "Network configuration {}; live update incomplete ({}): {error}. Refresh an affected VM to retry.",
                if committed { "saved" } else { "unchanged" },
                update.operation
            );
        }
        Ok(Network { id, spec })
    }

    pub(super) async fn ensure_network_policy_compatible(
        &self,
        network: &NetworkSpec,
        spec: &VmSpec,
        owner: &str,
    ) -> anyhow::Result<()> {
        let restricted = matches!(network.policy, NetworkPolicy::FiremageOnly);
        anyhow::ensure!(
            !restricted || spec.socket.is_none(),
            "Firemage-only networking requires a managed VM"
        );
        anyhow::ensure!(
            restricted || self.effective_egress(owner, spec).await?.is_none(),
            "Remove attached egress policies before leaving a Firemage-only network"
        );
        Ok(())
    }

    pub(super) async fn apply_network_rules(
        &self,
        rows: &[vms::Model],
        network: &NetworkSpec,
    ) -> anyhow::Result<()> {
        let mut rules = Vec::new();
        for row in rows {
            ensure_identity(row).await?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            self.ensure_network_policy_compatible(network, &spec, &row.owner_id)
                .await?;
            let attachment = spec
                .network
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing live network attachment"))?;
            let ports = self
                .effective_egress(&row.owner_id, &spec)
                .await?
                .map(|policy| policy.ports())
                .unwrap_or_default();
            rules.push(firemage_network::RulesReplacement {
                routing: self.network_routing()?,
                id: row.id.clone(),
                network: network.clone(),
                attachment: attachment.clone(),
                ports,
                monitor: self.monitor_rules_for_replace(&row.id).await,
            });
        }
        firemage_network::replace_rules(&rules).await?;
        for (rule, row) in rules.into_iter().zip(rows) {
            // Catalog recovery can precede proxy restoration in a fresh daemon.
            if self.is_egress_recovery_pending(row) {
                firemage_network::suspend(&self.network_routing()?, &rule.id).await?;
                continue;
            }
            firemage_network::resume(
                &self.network_routing()?,
                &rule.id,
                &rule.network,
                &rule.attachment,
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn fence_failed_network_update(&self, rows: &[vms::Model]) {
        for row in rows {
            let routing = self.network_routing();
            let gated = if let Ok(routing) = &routing {
                firemage_network::quiesce(routing, &row.id).await.is_ok()
            } else {
                false
            };
            let suspended = if let Ok(routing) = &routing {
                firemage_network::suspend(routing, &row.id).await.is_ok()
            } else {
                false
            };
            if !suspended
                && !gated
                && let (Some(pid), Some(start)) = (row.pid, &row.process_start)
                && let Err(error) = crate::process::stop(pid, start.clone()).await
            {
                tracing::error!(vm = %row.id, %error, "cannot isolate VM after network update failure");
            }
        }
    }
}

async fn ensure_identity(row: &vms::Model) -> anyhow::Result<()> {
    let (pid, start) = crate::process::from_socket(&row.socket).await?;
    anyhow::ensure!(
        Some(pid) == row.pid
            && row.process_start.as_deref() == Some(&start)
            && crate::process::is_alive(pid, &start),
        "Firecracker process identity changed"
    );
    Ok(())
}
