use crate::Runtime;
use firemage_wire::{EgressPolicy, VmSpec};
impl Runtime {
    pub(crate) async fn apply_live_egress(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let was_pending = self.is_egress_recovery_pending(row);
        let attachment = spec
            .network
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing egress network"))?;
        let network =
            firemage_queries::network(&self.db, &row.owner_id, &attachment.network).await?;
        let network: firemage_wire::NetworkSpec = serde_json::from_str(&network.spec)?;
        let policy = self.effective_egress(&row.owner_id, spec).await?;
        firemage_network::quiesce(&self.network_routing()?, &row.id).await?;
        let apply = async {
            self.egress()
                .await?
                .replace_many(vec![firemage_egress_proxy::Replacement {
                    id: row.id.clone(),
                    identity: network.identity(attachment)?,
                    policy: policy.clone(),
                    unix_grants: self.resolve_unix_grants(&row.owner_id, policy.as_ref())?,
                    secrets: std::sync::Arc::new(
                        self.secrets().await?.scoped(row.owner_id.clone()),
                    ),
                }])
                .await?;
            let ports = policy.as_ref().map(EgressPolicy::ports).unwrap_or_default();
            firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                routing: self.network_routing()?,
                id: row.id.clone(),
                network: network.clone(),
                attachment: attachment.clone(),
                ports: ports.clone(),
                monitor: self.netmon().monitor_rules_for_replace(&row.id).await,
            }])
            .await?;
            if let Some(capture) = self.netmon().capture(&row.id) {
                capture.set_listeners(firemage_runtime_netmon::listeners(&network, &ports));
            }
            firemage_network::resume(&self.network_routing()?, &row.id, &network, attachment)
                .await?;
            super::journal::durable_remove(&self.egress_pending(&row.id))?;
            if was_pending {
                self.set_state(row.clone(), &row.state, None, row.pid)
                    .await?;
            }
            anyhow::Ok(())
        }
        .await;
        match &apply {
            Ok(()) => {
                tracing::info!(vm = %row.id, log_source = "config", policies = spec.egress_policies.len(), recovered = was_pending, "live egress policy applied")
            }
            Err(error) => {
                tracing::warn!(vm = %row.id, log_source = "config", error = %format_args!("{error:#}"), "live egress policy failed; network suspended");
                let _ = firemage_network::suspend(&self.network_routing()?, &row.id).await;
                self.unregister_egress(&row.id).await;
            }
        }
        apply
    }
}
