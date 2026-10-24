use crate::Runtime;
use firemage_wire::{EgressPolicy, VmSpec};

impl Runtime {
    /// Resume capture from persisted effective monitoring without adding a new boot marker.
    pub async fn recover_captures(&self) -> anyhow::Result<()> {
        for row in firemage_queries::vms(&self.db, None).await? {
            if self.is_egress_recovery_pending(&row)
                || !matches!(row.state.as_str(), "running" | "paused" | "ready")
                || self.capture(&row.id).is_some()
            {
                continue;
            }
            let recovered = async {
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                self.ensure_runtime_network_identity(&row, &spec).await?;
                let run = self.capture_run(&row, &spec).await?;
                let effective = match &run {
                    Some(id) => {
                        let run =
                            firemage_queries::run(&self.db, &row.owner_id, &row.id, id).await?;
                        let mut effective = match run.overrides.as_deref() {
                            Some(json) => {
                                serde_json::from_str::<firemage_wire::RunOverrides>(json)?
                                    .apply(&spec)?
                            }
                            None => spec.clone(),
                        };
                        effective.monitoring = firemage_queries::run_monitoring(&run)?;
                        effective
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
                let plan = self.plan_monitor(super::CaptureReason::Recovery);
                let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
                let listeners = crate::network::listeners(&network, &ports);
                firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                    routing: self.network_routing()?,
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
