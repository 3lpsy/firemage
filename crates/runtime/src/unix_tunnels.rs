use crate::Runtime;
use firemage_wire::{EgressPolicy, TunnelDestination, UnixTunnelGrantStatus, VmSpec};

impl Runtime {
    pub(crate) fn resolve_unix_grants(
        &self,
        owner: &str,
        policy: Option<&EgressPolicy>,
    ) -> anyhow::Result<Vec<firemage_unix_tunnel::ResolvedGrant>> {
        let mut result = Vec::new();
        for tunnel in policy.into_iter().flat_map(|p| &p.tunnels) {
            if let TunnelDestination::Unix { grant } = &tunnel.destination {
                let resolved = self.authorize_unix_grant(owner, grant)?;
                if !result
                    .iter()
                    .any(|g: &firemage_unix_tunnel::ResolvedGrant| g.name() == grant)
                {
                    result.push(resolved);
                }
            }
        }
        if !result.is_empty() {
            let names: Vec<_> = result.iter().map(|grant| grant.name()).collect();
            tracing::debug!(log_source = "service", grants = ?names, "unix tunnel grants resolved");
        }
        Ok(result)
    }

    /// Grants visible to `owner`; only administrators see the peer identity.
    pub fn unix_tunnel_grants(&self, owner: &str, admin: bool) -> Vec<UnixTunnelGrantStatus> {
        self.config
            .unix_tunnel_grants
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter(|g| g.owners.iter().any(|id| id == owner))
            .map(|g| {
                let observation = self.observe_unix_grant(owner, &g.name);
                let peer = observation.as_ref().and_then(|o| o.peer).filter(|_| admin);
                UnixTunnelGrantStatus {
                    name: g.name.clone(),
                    status: observation.map_or("unavailable", |o| o.status).into(),
                    peer_uid: peer.map(|peer| peer.uid),
                    peer_uid_source: peer.map(|peer| source_name(peer.source).into()),
                }
            })
            .collect()
    }

    pub(crate) fn unix_grant_status(&self, owner: &str, name: &str) -> &'static str {
        self.observe_unix_grant(owner, name)
            .map_or("unavailable", |observation| observation.status)
    }

    fn observe_unix_grant(
        &self,
        owner: &str,
        name: &str,
    ) -> Option<firemage_unix_tunnel::Observation> {
        self.authorize_unix_grant(owner, name)
            .ok()
            .map(|grant| firemage_unix_tunnel::observe(&grant))
    }

    fn authorize_unix_grant(
        &self,
        owner: &str,
        name: &str,
    ) -> anyhow::Result<firemage_unix_tunnel::ResolvedGrant> {
        firemage_unix_tunnel::authorize(
            self.config
                .unix_tunnel_grants
                .as_deref()
                .unwrap_or_default(),
            &self.config.reserved_peers(),
            owner,
            name,
        )
    }

    pub(crate) async fn configured_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        self.compose_egress(owner, spec, None, None, false).await
    }

    pub async fn shutdown_egress(&self) {
        self.hardware().shutdown_hardware().await;
        if let Some(manager) = self.egress.get() {
            manager.shutdown().await;
        }
    }
}

fn source_name(source: firemage_unix_tunnel::PeerSource) -> &'static str {
    match source {
        firemage_unix_tunnel::PeerSource::Configured => "configured",
        firemage_unix_tunnel::PeerSource::Discovered => "discovered",
    }
}
