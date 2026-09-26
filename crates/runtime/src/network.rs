use crate::Runtime;
use firemage_wire::{MonitoringSpec, NetworkAttachment, VmSpec};

impl Runtime {
    pub(crate) async fn normalize_network(
        &self,
        owner: &str,
        spec: &mut VmSpec,
    ) -> anyhow::Result<()> {
        if let Some(attachment) = &mut spec.network {
            attachment.network = firemage_queries::network(&self.db, owner, &attachment.network)
                .await?
                .id;
        }
        Ok(())
    }

    /// Creates the TAP, filters and egress registration; `monitoring` is the effective
    /// setting of this boot and starts a capture whose failure fails the start.
    pub(crate) async fn network_tap(
        &self,
        row: &firemage_orm::vms::Model,
        net: &NetworkAttachment,
        monitoring: &MonitoringSpec,
    ) -> anyhow::Result<String> {
        let _guard = self.lock("networks").await;
        let definition = firemage_queries::network(&self.db, &row.owner_id, &net.network).await?;
        for other in firemage_queries::vms(&self.db, None).await? {
            if other.id != row.id
                && !matches!(other.state.as_str(), "defined" | "stopped" | "failed")
            {
                let other: VmSpec = serde_json::from_str(&other.spec)?;
                anyhow::ensure!(
                    !other.network.is_some_and(|n| n.address == net.address),
                    "VM IP address already in use"
                );
            }
        }
        let network: firemage_wire::NetworkSpec = serde_json::from_str(&definition.spec)?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let ports = self
            .effective_egress(&row.owner_id, &spec)
            .await?
            .map(|p| p.ports())
            .unwrap_or_default();
        let uid = if spec.security.mode == firemage_wire::IsolationMode::Jailed {
            Some(self.jail_uid(&row.id)?)
        } else {
            None
        };
        let plan = (!monitoring.is_off()).then(|| self.plan_monitor());
        let tap = firemage_network::create_monitored(
            &row.id,
            &network,
            net,
            &ports,
            uid,
            plan.as_ref().map(|plan| plan.rules),
        )
        .await?;
        if let Err(error) = self.register_egress(row, &spec, &network).await {
            let _ = firemage_network::remove(&row.id).await;
            return Err(error);
        }
        if let Some(plan) = plan {
            let run = self.capture_run(row, &spec).await?;
            let listeners = listeners(&network, &ports);
            if let Err(error) = self
                .start_capture(row, net, monitoring, plan, run, listeners)
                .await
            {
                self.unregister_egress(&row.id).await;
                let _ = firemage_network::remove(&row.id).await;
                return Err(error);
            }
        }
        Ok(tap)
    }
}

/// Gateway endpoints of the VM's proxy and tunnel listeners, for the `proxied` flow verdict.
pub(crate) fn listeners(
    network: &firemage_wire::NetworkSpec,
    ports: &[u16],
) -> Vec<(std::net::IpAddr, u16)> {
    let gateway = std::net::IpAddr::from(network.gateway);
    ports.iter().map(|port| (gateway, *port)).collect()
}
