use super::*;
use firemage_wire::NetworkIdentity;
use std::collections::HashSet;

impl EgressManager {
    /// Checks live broker listener availability without publishing routes or changing registrations.
    pub async fn preflight_brokers(
        &self,
        id: &str,
        identity: &NetworkIdentity,
        ports: &[u16],
    ) -> Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        let unique: HashSet<_> = ports.iter().copied().collect();
        anyhow::ensure!(
            ports.len() <= 32
                && unique.len() == ports.len()
                && ports.iter().all(|port| *port >= 1024),
            "invalid internal broker ports"
        );
        let _mutation = self.inner.mutation.lock().await;
        anyhow::ensure!(
            !self.inner.shutdown.is_cancelled(),
            "egress manager is shut down"
        );
        let state = self.inner.shared.state.read().await;
        ensure_identity(&state, id, identity, &unique)?;
        let mut pending = Vec::new();
        for key in identity.pairs().iter().flat_map(|pair| {
            ports
                .iter()
                .map(move |port| SocketAddr::new(pair.gateway(), *port))
        }) {
            if !state.listeners.contains_key(&key) {
                pending.push(sockets::bind(key)?);
            }
        }
        Ok(())
    }
}

pub(super) fn ensure_identity(
    state: &State,
    id: &str,
    identity: &NetworkIdentity,
    ports: &HashSet<u16>,
) -> Result<()> {
    if let Some(entry) = state.registrations.get(id) {
        anyhow::ensure!(
            &entry.identity == identity,
            "broker network identity changed"
        );
        anyhow::ensure!(
            entry
                .policy
                .ports()
                .iter()
                .all(|port| !ports.contains(port)),
            "internal broker port conflicts with egress policy"
        );
    }
    anyhow::ensure!(
        state.registrations.iter().all(|(vm, entry)| vm == id
            || entry.identity.pairs().iter().all(|existing| identity
                .pairs()
                .iter()
                .all(|pair| pair.guest() != existing.guest()))),
        "guest IP already registered"
    );
    Ok(())
}
