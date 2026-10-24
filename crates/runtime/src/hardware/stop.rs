use super::state::Active;
use crate::Runtime;

impl Runtime {
    pub(crate) async fn stop_hardware_vm(&self, id: &str) -> anyhow::Result<()> {
        if let Some(active) = self.hardware.sessions.lock().await.get(id) {
            stop_authorities(active);
        }
        let raw = self.stop_raw_usb_vm(id).await;
        let services = self.stop_hardware_services(id).await;
        raw.and(services)
    }

    pub(crate) async fn stop_hardware_services(&self, id: &str) -> anyhow::Result<()> {
        let Some(mut active) = self.hardware.sessions.lock().await.remove(id) else {
            return Ok(());
        };
        self.stop_hardware_generation(id, &mut active).await
    }

    pub(super) async fn stop_hardware_generation(
        &self,
        id: &str,
        active: &mut Active,
    ) -> anyhow::Result<()> {
        tracing::info!(vm = id, "hardware detached");
        stop_authorities(active);
        let _ports_guard = self.lock(&format!("broker-ports:{id}")).await;
        let fence_result = if let Some(manager) = self.egress.get() {
            manager
                .fence_broker_group(id, Some(firemage_egress_proxy::BrokerGroup::Hardware))
                .await
        } else {
            Ok(())
        };
        let ports = if let Some(manager) = self.egress.get() {
            manager
                .broker_ports_except(id, firemage_egress_proxy::BrokerGroup::Hardware)
                .await
        } else {
            Vec::new()
        };
        let network_result = firemage_network::replace_broker_ports(id, ports).await;
        if network_result.is_err() {
            let _ = self.mark_egress_pending(id);
            if let Ok(row) = firemage_queries::vm(&self.db, &active.owner, id).await {
                self.fence_failed_network_update(std::slice::from_ref(&row))
                    .await;
            }
        }
        for worker in &active.workers {
            worker.shutdown().await;
        }
        if let Some(backend) = &active.bluetooth {
            backend.shutdown().await;
        }
        active.claims.take();
        // Keep fenced listener ports reserved until their firewall leases are removed.
        let routes_result = if network_result.is_ok() {
            if let Some(manager) = self.egress.get() {
                manager
                    .replace_broker_group(
                        id,
                        active.identity.clone(),
                        firemage_egress_proxy::BrokerGroup::Hardware,
                        Vec::new(),
                    )
                    .await
                    .map(drop)
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        if let Some(events) = active.events.take() {
            events.shutdown().await;
        }
        fence_result.and(network_result).and(routes_result)
    }
}

pub(super) fn stop_authorities(active: &Active) {
    if let Some(usbmuxd) = &active.usbmuxd {
        usbmuxd.revoke();
    }
    if let Some(bluetooth) = &active.bluetooth {
        bluetooth.revoke();
    }
}
