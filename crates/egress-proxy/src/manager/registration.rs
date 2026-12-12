use super::*;
use anyhow::ensure;

impl EgressManager {
    pub async fn register(
        &self,
        id: &str,
        guest: Ipv4Addr,
        gateway: Ipv4Addr,
        policy: EgressPolicy,
        secrets: Arc<dyn SecretResolver>,
    ) -> Result<()> {
        self.register_with_unix(id, guest, gateway, policy, secrets, Vec::new())
            .await
    }

    pub async fn register_with_unix(
        &self,
        id: &str,
        guest: Ipv4Addr,
        gateway: Ipv4Addr,
        policy: EgressPolicy,
        secrets: Arc<dyn SecretResolver>,
        unix_grants: Vec<firemage_unix_tunnel::ResolvedGrant>,
    ) -> Result<()> {
        let pair = firemage_wire::GuestGateway::new(guest.into(), gateway.into())?;
        self.register_network(
            id,
            firemage_wire::NetworkIdentity::new(vec![pair])?,
            policy,
            secrets,
            unix_grants,
        )
        .await
    }

    pub async fn register_network(
        &self,
        id: &str,
        identity: firemage_wire::NetworkIdentity,
        policy: EgressPolicy,
        secrets: Arc<dyn SecretResolver>,
        unix_grants: Vec<firemage_unix_tunnel::ResolvedGrant>,
    ) -> Result<()> {
        ensure_unix_grants(&policy, &unix_grants)?;
        policy.validate()?;
        policy.ensure_resolved_upstreams()?;
        ensure!(!id.is_empty(), "invalid VM egress identity");
        let _mutation = self.inner.mutation.lock().await;
        ensure!(
            !self.inner.shutdown.is_cancelled(),
            "egress manager is shut down"
        );
        let mut state = self.inner.shared.state.write().await;
        ensure!(
            !state.registrations.contains_key(id),
            "VM egress already registered"
        );
        ensure!(
            !state
                .registrations
                .values()
                .any(|v| v.identity.pairs().iter().any(|existing| identity
                    .pairs()
                    .iter()
                    .any(|pair| pair.guest() == existing.guest()))),
            "guest IP already registered"
        );
        let ports = policy.ports();
        let mut pending = Vec::new();
        for key in identity.pairs().iter().flat_map(|pair| {
            ports
                .iter()
                .map(move |port| SocketAddr::new(pair.gateway(), *port))
        }) {
            if !state.listeners.contains_key(&key) {
                pending.push((key, sockets::bind(key)?));
            }
        }
        tracing::info!(vm = %id, ports = ?ports, guests = identity.pairs().len(), "egress registered");
        state.registrations.insert(
            id.to_owned(),
            Registration {
                socks_budget: crate::socks::Budget::new(&policy),
                identity,
                policy,
                egress_enabled: true,
                brokers: Vec::new(),
                secrets,
                unix_grants,
                cancel: self.inner.shutdown.child_token(),
                connections: Arc::new(Semaphore::new(128)),
                tasks: TaskTracker::new(),
            },
        );
        for (key, listener) in pending {
            state
                .listeners
                .insert(key, self.inner.spawn_listener(key, listener));
        }
        Ok(())
    }
}

pub(super) fn ensure_unix_grants(
    policy: &EgressPolicy,
    grants: &[firemage_unix_tunnel::ResolvedGrant],
) -> Result<()> {
    for tunnel in &policy.tunnels {
        if let firemage_egress_policy::TunnelDestination::Unix { grant } = &tunnel.destination {
            ensure!(
                grants.iter().any(|resolved| resolved.name() == grant),
                "Unix socket grant unavailable"
            );
        }
    }
    ensure!(grants.iter().all(|grant| policy.tunnels.iter().any(|tunnel| matches!(
        &tunnel.destination, firemage_egress_policy::TunnelDestination::Unix { grant: name } if name == grant.name()
    ))), "unexpected Unix socket grant");
    Ok(())
}
