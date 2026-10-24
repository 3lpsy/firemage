use crate::Runtime;
use firemage_wire::{MonitoringSpec, NetworkAttachment, VmSpec};

impl Runtime {
    pub(crate) fn network_routing(&self) -> anyhow::Result<firemage_network::RoutingContext> {
        firemage_network::RoutingContext::new(
            &self.config.data_dir(),
            self.config.network_route_table(),
            self.config.network_rule_priority(),
        )
    }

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
        gateway_mac: Option<&str>,
    ) -> anyhow::Result<String> {
        let _guard = self.lock("networks").await;
        let definition = firemage_queries::network(&self.db, &row.owner_id, &net.network).await?;
        let others = firemage_queries::vms(&self.db, None).await?;
        ensure_unique_host_names(&row.id, others.iter().map(|other| other.id.as_str()))?;
        for other in others {
            if other.id != row.id
                && !matches!(other.state.as_str(), "defined" | "stopped" | "failed")
            {
                let other: VmSpec = serde_json::from_str(&other.spec)?;
                anyhow::ensure!(
                    !other.network.is_some_and(|n| n
                        .addresses()
                        .iter()
                        .any(|address| net.addresses().contains(address))),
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
        let plan =
            (!monitoring.is_off()).then(|| self.plan_monitor(crate::netmon::CaptureReason::Boot));
        let resolved_mac = gateway_mac
            .map(str::to_owned)
            .map(Ok)
            .unwrap_or_else(|| firemage_network::tap_mac(&row.id))?;
        let routing = self.network_routing()?;
        let tap = firemage_network::create_monitored_with_mac(
            &routing,
            &row.id,
            &network,
            net,
            &ports,
            uid,
            plan.as_ref().map(|plan| plan.rules),
            &resolved_mac,
        )
        .await?;
        if let Err(error) = self.register_egress(row, &spec, &network).await {
            let _ = firemage_network::remove(&self.network_routing()?, &row.id).await;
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
                let _ = firemage_network::remove(&self.network_routing()?, &row.id).await;
                return Err(error);
            }
        }
        if let Err(error) = std::fs::remove_file(self.egress_pending(&row.id))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            self.unregister_egress(&row.id).await;
            let _ = firemage_network::remove(&self.network_routing()?, &row.id).await;
            return Err(error.into());
        }
        Ok(tap)
    }
}

/// Gateway endpoints of the VM's proxy and tunnel listeners, for the `proxied` flow verdict.
pub(crate) fn listeners(
    network: &firemage_wire::NetworkSpec,
    ports: &[u16],
) -> Vec<(std::net::IpAddr, u16)> {
    network
        .gateways()
        .into_iter()
        .flat_map(|gateway| ports.iter().map(move |port| (gateway, *port)))
        .collect()
}

/// TAP and nft names use 40 bits of the VM id; a VM whose names match another's would tear
/// that VM's network down on stop or delete, so it may not start.
pub(crate) fn ensure_unique_host_names<'a>(
    id: &str,
    others: impl IntoIterator<Item = &'a str>,
) -> anyhow::Result<()> {
    let (tap, _) = firemage_network::identifiers(id)?;
    for other in others {
        if other != id && firemage_network::identifiers(other).is_ok_and(|(name, _)| name == tap) {
            anyhow::bail!(
                "VM host network name {tap} collides with VM {other}; duplicate this VM to get a new id"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/network_tests.rs"]
mod tests;
