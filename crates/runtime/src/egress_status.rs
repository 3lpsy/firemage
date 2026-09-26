use crate::Runtime;
use firemage_wire::{EgressStatus, EgressTunnelStatus, NetworkPolicy, NetworkSpec, VmSpec};

impl Runtime {
    /// Effective proxy and tunnel routes of one VM, with the interception CA fingerprint.
    pub async fn egress_status(&self, owner: &str, id: &str) -> anyhow::Result<EgressStatus> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let policy = self.effective_egress(owner, &spec).await?;
        let network = match &spec.network {
            Some(net) => {
                let row = firemage_queries::network(&self.db, owner, &net.network).await?;
                Some(serde_json::from_str::<NetworkSpec>(&row.spec)?)
            }
            None => None,
        };
        let gateway = network.as_ref().map(|network| network.gateway);
        let restricted_network = network
            .as_ref()
            .is_some_and(|network| matches!(network.policy, NetworkPolicy::FiremageOnly));
        let http = policy.as_ref().and_then(|policy| policy.http.as_ref());
        let proxy_url = gateway
            .zip(http)
            .map(|(gateway, http)| format!("http://{gateway}:{}", http.port));
        let tunnels = policy
            .as_ref()
            .map(|policy| {
                policy
                    .tunnels
                    .iter()
                    .map(|tunnel| EgressTunnelStatus {
                        name: tunnel.name.clone(),
                        listen_port: tunnel.listen_port,
                        target_host: tunnel.target_host.clone(),
                        target_port: tunnel.target_port,
                        endpoint: gateway.map(|ip| format!("{ip}:{}", tunnel.listen_port)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ca_fingerprint = if http.is_some() {
            Some(self.egress().await?.ca_fingerprint())
        } else {
            None
        };
        Ok(EgressStatus {
            enabled: policy.is_some(),
            active: self.is_egress_active(id).await,
            restricted_network,
            gateway,
            proxy_url,
            http_rules: http.map(|http| http.rules.clone()),
            tunnels,
            upstream: policy.as_ref().and_then(|policy| policy.upstream.clone()),
            ca_url: "/v1/egress/ca".into(),
            ca_fingerprint,
        })
    }
}
