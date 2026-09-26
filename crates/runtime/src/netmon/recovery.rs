use crate::Runtime;
use firemage_wire::{EgressPolicy, VmSpec};

impl Runtime {
    /// Re-attaches capture to live VMs after a daemon restart: the effective spec (a Job's
    /// recorded overrides applied) says whether monitoring is on. Rows written before the
    /// restart stay; no marker is written, a restart is not a boot.
    pub async fn recover_captures(&self) -> anyhow::Result<()> {
        for row in firemage_queries::vms(&self.db, None).await? {
            if !matches!(row.state.as_str(), "running" | "paused" | "ready")
                || self.capture(&row.id).is_some()
            {
                continue;
            }
            let recovered = async {
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                let run = self.capture_run(&row, &spec).await?;
                let effective = match &run {
                    Some(id) => {
                        let run =
                            firemage_queries::run(&self.db, &row.owner_id, &row.id, id).await?;
                        match run.overrides.as_deref() {
                            Some(json) => {
                                serde_json::from_str::<firemage_wire::RunOverrides>(json)?
                                    .apply(&spec)?
                            }
                            None => spec.clone(),
                        }
                    }
                    None => spec.clone(),
                };
                let Some(net) = &effective.network else {
                    return anyhow::Ok(());
                };
                if effective.monitoring.is_off() {
                    return Ok(());
                }
                let network = self.network_spec(&row.owner_id, net).await?;
                let policy = self.effective_egress(&row.owner_id, &effective).await?;
                let plan = self.plan_monitor();
                let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
                let listeners = crate::network::listeners(&network, &ports);
                firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                    id: row.id.clone(),
                    network,
                    attachment: net.clone(),
                    ports,
                    monitor: Some(plan.rules),
                }])
                .await?;
                self.start_capture(&row, net, &effective.monitoring, plan, run, listeners)
                    .await
            }
            .await;
            if let Err(error) = recovered {
                tracing::warn!(vm = %row.id, "network capture recovery failed: {error}");
            }
        }
        Ok(())
    }
}
