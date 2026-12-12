use crate::{
    ca::Authority,
    sink::{EgressSink, NoopSink},
};
use anyhow::Result;
use firemage_egress_policy::EgressPolicy;
use firemage_request_signing::SecretResolver;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, RwLock, Semaphore},
};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
mod broker;
mod broker_preflight;
mod connection;
pub use broker::{BrokerConnection, BrokerGroup, BrokerHandler, BrokerRoute};
mod limits;
mod listen;
mod peer_sink;
mod registration;
mod replacement;
mod sockets;
use registration::ensure_unix_grants;
pub use replacement::Replacement;

type ListenerKey = SocketAddr;
#[derive(Clone)]
pub struct EgressManager {
    inner: Arc<Inner>,
}
struct Inner {
    shared: Arc<Shared>,
    mutation: Mutex<()>,
    shutdown: CancellationToken,
}
/// What every listener task and connection of one manager uses.
struct Shared {
    socks_udp: Arc<crate::socks::UdpResources>,
    client_identities: std::sync::OnceLock<Arc<dyn crate::ClientIdentityConnector>>,
    ca: Arc<Authority>,
    state: RwLock<State>,
    sink: Arc<dyn EgressSink>,
    body_budget: Arc<Semaphore>,
}
#[derive(Default)]
struct State {
    registrations: HashMap<String, Registration>,
    listeners: HashMap<ListenerKey, Listener>,
}
struct Listener {
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}
#[derive(Clone)]
struct Registration {
    socks_budget: crate::socks::Budget,
    identity: firemage_wire::NetworkIdentity,
    policy: EgressPolicy,
    egress_enabled: bool,
    brokers: Vec<BrokerRoute>,
    secrets: Arc<dyn SecretResolver>,
    unix_grants: Vec<firemage_unix_tunnel::ResolvedGrant>,
    cancel: CancellationToken,
    connections: Arc<Semaphore>,
    tasks: TaskTracker,
}

#[cfg(test)]
mod tests;

impl Registration {
    fn ports(&self) -> Vec<u16> {
        self.policy
            .ports()
            .into_iter()
            .chain(self.brokers.iter().map(|route| route.port))
            .collect()
    }
    fn is_listener(&self, key: ListenerKey) -> bool {
        self.identity
            .pairs()
            .iter()
            .any(|pair| pair.gateway() == key.ip())
            && self.ports().contains(&key.port())
    }
}

impl Inner {
    fn spawn_listener(&self, key: ListenerKey, listener: TcpListener) -> Listener {
        let cancel = self.shutdown.child_token();
        let task = tokio::spawn(listen::listen(
            listener,
            key,
            self.shared.clone(),
            cancel.clone(),
        ));
        Listener { cancel, task }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

impl EgressManager {
    pub async fn new(directory: impl AsRef<Path>) -> Result<Self> {
        Self::new_with_sink(directory, Arc::new(NoopSink)).await
    }
    /// One sink per manager receives every proxy and tunnel outcome, keyed by VM id.
    pub async fn new_with_sink(
        directory: impl AsRef<Path>,
        sink: Arc<dyn EgressSink>,
    ) -> Result<Self> {
        limits::raise_open_files();
        Ok(Self {
            inner: Arc::new(Inner {
                shared: Arc::new(Shared {
                    socks_udp: Arc::new(crate::socks::UdpResources::new()?),
                    client_identities: Default::default(),
                    ca: Arc::new(Authority::load(directory.as_ref())?),
                    state: RwLock::default(),
                    sink,
                    body_budget: Arc::new(Semaphore::new(crate::forwarding::BUFFERED_BODY_BUDGET)),
                }),
                mutation: Mutex::new(()),
                shutdown: CancellationToken::new(),
            }),
        })
    }
    pub fn with_socks_udp_grants(self, grants: Arc<dyn crate::SocksUdpGrants>) -> Result<Self> {
        self.inner
            .shared
            .socks_udp
            .grants
            .set(grants)
            .map_err(|_| anyhow::anyhow!("SOCKS UDP grant adapter already configured"))?;
        Ok(self)
    }
    pub fn socks_udp_capability(
        &self,
        id: &str,
        proxy: &firemage_egress_policy::UpstreamProxy,
    ) -> firemage_wire::UdpCapability {
        self.inner.shared.socks_udp.checks.get(id, proxy)
    }
    pub fn socks_udp_startup_hold_secs(&self) -> u64 {
        self.inner
            .shared
            .socks_udp
            .gateways
            .startup_hold_remaining()
            .as_secs()
    }
    pub fn with_client_identities(
        self,
        connector: Arc<dyn crate::ClientIdentityConnector>,
    ) -> Result<Self> {
        self.inner
            .shared
            .client_identities
            .set(connector)
            .map_err(|_| anyhow::anyhow!("client credential connector is already configured"))?;
        Ok(self)
    }
    pub fn ca_certificate_pem(&self) -> String {
        self.inner.shared.ca.pem()
    }
    pub fn ca_fingerprint(&self) -> String {
        self.inner.shared.ca.fingerprint()
    }
    /// Snapshot the applied policy for owner-authorized runtime generation reporting.
    pub async fn applied_policy(&self, id: &str) -> Option<EgressPolicy> {
        self.inner
            .shared
            .state
            .read()
            .await
            .registrations
            .get(id)
            .filter(|registration| registration.egress_enabled)
            .map(|registration| registration.policy.clone())
    }

    pub async fn socks_counts(&self, id: &str) -> (usize, usize) {
        let state = self.inner.shared.state.read().await;
        let Some(entry) = state.registrations.get(id) else {
            return (0, 0);
        };
        let Some(listener) = &entry.policy.socks_listener else {
            return (0, 0);
        };
        (
            usize::from(listener.limits.connections)
                .saturating_sub(entry.socks_budget.connections.available_permits()),
            usize::from(listener.limits.associations)
                .saturating_sub(entry.socks_budget.associations.available_permits()),
        )
    }
    pub async fn is_registered(&self, id: &str) -> bool {
        self.inner
            .shared
            .state
            .read()
            .await
            .registrations
            .contains_key(id)
    }

    pub async fn is_egress_registered(&self, id: &str) -> bool {
        self.inner
            .shared
            .state
            .read()
            .await
            .registrations
            .get(id)
            .is_some_and(|entry| entry.egress_enabled)
    }

    pub async fn shutdown(&self) {
        self.inner.shutdown.cancel();
        let ids: Vec<_> = self
            .inner
            .shared
            .state
            .read()
            .await
            .registrations
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.unregister(&id).await;
        }
    }

    pub async fn unregister(&self, id: &str) {
        let _mutation = self.inner.mutation.lock().await;
        let mut state = self.inner.shared.state.write().await;
        let previous = state.registrations.remove(id);
        if let Some(entry) = &previous {
            tracing::info!(vm = %id, brokers = entry.brokers.len(), "egress unregistered");
            for broker in &entry.brokers {
                broker.cancel.cancel();
                broker.tasks.close();
            }
            entry.cancel.cancel();
            entry.tasks.close();
        }
        let unused: Vec<_> = state
            .listeners
            .keys()
            .filter(|key| !state.registrations.values().any(|v| v.is_listener(**key)))
            .copied()
            .collect();
        let mut tasks = Vec::new();
        for key in unused {
            if let Some(listener) = state.listeners.remove(&key) {
                listener.cancel.cancel();
                tasks.push(listener.task);
            }
        }
        drop(state);
        if let Some(entry) = previous {
            entry.tasks.wait().await;
            for broker in entry.brokers {
                broker.tasks.wait().await;
            }
        }
        for task in tasks {
            let _ = task.await;
        }
    }
}

/// First line of an error, bounded; upstream detail never leaks credentials this way.
pub(crate) fn short_reason(error: &anyhow::Error) -> String {
    let text = error.to_string();
    let line = text.lines().next().unwrap_or_default();
    line.chars().take(160).collect()
}
