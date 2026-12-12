use super::*;
use anyhow::ensure;
use std::collections::HashSet;

pub struct Replacement {
    pub id: String,
    pub identity: firemage_wire::NetworkIdentity,
    pub policy: Option<EgressPolicy>,
    pub secrets: Arc<dyn SecretResolver>,
    pub unix_grants: Vec<firemage_unix_tunnel::ResolvedGrant>,
}

impl EgressManager {
    /// Bind every new listener before replacing registrations and revoking old connections.
    pub async fn replace_many(&self, replacements: Vec<Replacement>) -> Result<()> {
        let mut ids = HashSet::new();
        let mut guests = HashSet::new();
        for update in &replacements {
            ensure!(
                !update.id.is_empty()
                    && ids.insert(update.id.clone())
                    && update
                        .identity
                        .pairs()
                        .iter()
                        .all(|pair| guests.insert(pair.guest())),
                "invalid or duplicate VM egress identity"
            );
            if let Some(policy) = &update.policy {
                ensure_unix_grants(policy, &update.unix_grants)?;
                policy.validate()?;
                policy.ensure_resolved_upstreams()?;
            }
        }
        let _mutation = self.inner.mutation.lock().await;
        ensure!(
            !self.inner.shutdown.is_cancelled(),
            "egress manager is shut down"
        );
        let mut state = self.inner.shared.state.write().await;
        ensure!(
            state
                .registrations
                .iter()
                .all(|(id, entry)| ids.contains(id)
                    || !entry
                        .identity
                        .pairs()
                        .iter()
                        .any(|pair| guests.contains(&pair.guest()))),
            "guest IP already registered"
        );
        for update in &replacements {
            if let Some(entry) = state.registrations.get(&update.id) {
                anyhow::ensure!(
                    entry.brokers.is_empty() || entry.identity == update.identity,
                    "broker network identity changed"
                );
                let ports = update
                    .policy
                    .as_ref()
                    .map(EgressPolicy::ports)
                    .unwrap_or_default();
                anyhow::ensure!(
                    entry
                        .brokers
                        .iter()
                        .all(|route| !ports.contains(&route.port)),
                    "egress listener conflicts with internal broker port"
                );
            }
        }
        let mut pending = HashMap::new();
        for update in &replacements {
            for key in update.identity.pairs().iter().flat_map(|pair| {
                update
                    .policy
                    .iter()
                    .flat_map(EgressPolicy::ports)
                    .map(move |port| SocketAddr::new(pair.gateway(), port))
            }) {
                if !state.listeners.contains_key(&key) && !pending.contains_key(&key) {
                    pending.insert(key, sockets::bind(key)?);
                }
            }
        }
        let mut previous = Vec::new();
        for update in replacements {
            let mut brokers = Vec::new();
            let mut connections = Arc::new(Semaphore::new(128));
            if let Some(entry) = state.registrations.remove(&update.id) {
                brokers = entry.brokers.clone();
                connections = entry.connections.clone();
                entry.cancel.cancel();
                entry.tasks.close();
                previous.push(entry);
            }
            tracing::info!(
                vm = %update.id,
                ports = ?update.policy.as_ref().map(EgressPolicy::ports).unwrap_or_default(),
                egress = update.policy.is_some(),
                "egress registration replaced"
            );
            if update.policy.is_some() || !brokers.is_empty() {
                let egress_enabled = update.policy.is_some();
                let policy = update.policy.unwrap_or_default();
                state.registrations.insert(
                    update.id,
                    Registration {
                        socks_budget: crate::socks::Budget::new(&policy),
                        identity: update.identity,
                        policy,
                        egress_enabled,
                        brokers,
                        secrets: update.secrets,
                        unix_grants: update.unix_grants,
                        cancel: self.inner.shutdown.child_token(),
                        connections,
                        tasks: TaskTracker::new(),
                    },
                );
            }
        }
        for (key, listener) in pending {
            state
                .listeners
                .insert(key, self.inner.spawn_listener(key, listener));
        }
        let unused: Vec<_> = state
            .listeners
            .keys()
            .filter(|key| {
                !state
                    .registrations
                    .values()
                    .any(|entry| entry.is_listener(**key))
            })
            .copied()
            .collect();
        let mut closed = Vec::new();
        for key in unused {
            if let Some(listener) = state.listeners.remove(&key) {
                listener.cancel.cancel();
                closed.push(listener.task);
            }
        }
        drop(state);
        for entry in previous {
            entry.tasks.wait().await;
        }
        for task in closed {
            let _ = task.await;
        }
        Ok(())
    }
}
