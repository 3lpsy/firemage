use crate::Netmon;
use firemage_wire::{EgressPolicy, VmSpec};

impl Netmon<'_> {
    /// Resume capture from persisted effective monitoring without adding a new boot marker.
    pub async fn recover_captures(&self) -> anyhow::Result<()> {
        for row in firemage_queries::vms(self.host.db(), None).await? {
            if self.host.is_egress_recovery_pending(&row)
                || !matches!(row.state.as_str(), "running" | "paused" | "ready")
                || self.try_capture(&row.id)?.is_some()
            {
                continue;
            }
            if let Err(error) = self.recover_capture(&row).await {
                tracing::warn!(vm = %row.id, "network capture recovery failed: {error}");
            }
        }
        Ok(())
    }

    /// Starts the capture a live VM's effective monitoring asks for, reinstalling its rules.
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "network"))]
    pub async fn recover_capture(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        self.host
            .ensure_runtime_network_identity(row, &spec)
            .await?;
        let run = self.capture_run(row, &spec).await?;
        let effective = match &run {
            Some(id) => {
                let run = firemage_queries::run(self.host.db(), &row.owner_id, &row.id, id).await?;
                let mut effective = match run.overrides.as_deref() {
                    Some(json) => {
                        serde_json::from_str::<firemage_wire::RunOverrides>(json)?.apply(&spec)?
                    }
                    None => spec.clone(),
                };
                effective.monitoring = firemage_queries::run_monitoring(&run)?;
                effective
            }
            None => spec.clone(),
        };
        let Some(net) = &effective.network else {
            return Ok(());
        };
        if effective.monitoring.is_off() {
            return Ok(());
        }
        let network = self.network_spec(&row.owner_id, net).await?;
        let policy = self
            .host
            .effective_egress(&row.owner_id, &effective)
            .await?;
        let plan = self.plan_monitor(super::CaptureReason::Recovery);
        let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
        let listeners = crate::listeners(&network, &ports);
        firemage_network::replace_rules(&[firemage_network::RulesReplacement {
            routing: self.host.network_routing()?,
            id: row.id.clone(),
            network,
            attachment: net.clone(),
            ports,
            monitor: Some(plan.rules),
        }])
        .await?;
        self.start_capture(row, net, &effective.monitoring, plan, run, listeners)
            .await
    }
}
