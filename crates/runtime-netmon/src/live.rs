use super::reasons::{CaptureReason, CaptureStopReason};
use crate::Netmon;
use firemage_orm::vms;
use firemage_wire::{EgressPolicy, VmSpec};

impl Netmon<'_> {
    /// Reconcile the saved monitoring setting on the current TAP without restarting proxies.
    pub async fn apply_monitoring_live(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let net = spec.network.as_ref().ok_or_else(|| {
            firemage_errors::conflict!("monitoring requires an existing managed network interface")
        })?;
        let _guard = self.host.lock("networks").await;
        let active = self.try_capture(&row.id)?;
        if active.as_ref().is_some_and(|capture| {
            !capture.admission_closed.is_cancelled()
                && !spec.monitoring.is_off()
                && capture.level == spec.monitoring.level
        }) {
            return Ok(());
        }
        let network = self.network_spec(&row.owner_id, net).await?;
        let policy = self.host.effective_egress(&row.owner_id, spec).await?;
        let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
        let reason = if active.is_some() {
            CaptureReason::MonitoringLevelChanged
        } else {
            CaptureReason::MonitoringEnabled
        };
        let stop_reason = if spec.monitoring.is_off() {
            CaptureStopReason::MonitoringDisabled
        } else {
            CaptureStopReason::MonitoringLevelChanged
        };
        self.stop_capture_for(&row.id, stop_reason).await?;
        let plan = (!spec.monitoring.is_off()).then(|| self.plan_monitor(reason));
        let listeners = crate::listeners(&network, &ports);
        firemage_network::replace_rules(&[firemage_network::RulesReplacement {
            routing: self.host.network_routing()?,
            id: row.id.clone(),
            network,
            attachment: net.clone(),
            ports,
            monitor: plan.as_ref().map(|plan| plan.rules),
        }])
        .await?;
        if let Some(plan) = plan {
            let run = self.capture_run(row, spec).await?;
            self.start_capture(row, net, &spec.monitoring, plan, run, listeners)
                .await?;
        }
        Ok(())
    }
}
