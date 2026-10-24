use super::*;
use std::{future::Future, net::IpAddr, pin::Pin};
use tokio::net::TcpStream;

/// Host-created broker capability. It cannot be supplied by serialized VM or egress policy input.
#[derive(Clone)]
pub struct BrokerRoute {
    pub(crate) port: u16,
    pub(crate) group: BrokerGroup,
    pub(crate) generation: u64,
    pub(crate) run: Option<String>,
    pub(crate) handler: Arc<dyn BrokerHandler>,
    pub(crate) cancel: CancellationToken,
    pub(crate) tasks: TaskTracker,
}
impl BrokerRoute {
    pub fn new(
        port: u16,
        generation: u64,
        run: Option<String>,
        handler: Arc<dyn BrokerHandler>,
    ) -> Result<Self> {
        anyhow::ensure!(
            port >= 1024 && generation > 0,
            "invalid internal broker route"
        );
        if let Some(run) = &run {
            firemage_wire::ensure_asset_id(run)?;
        }
        Ok(Self {
            port,
            group: BrokerGroup::Hardware,
            generation,
            run,
            handler,
            cancel: CancellationToken::new(),
            tasks: TaskTracker::new(),
        })
    }
    pub fn with_group(mut self, group: BrokerGroup) -> Self {
        self.group = group;
        self
    }
    pub fn port(&self) -> u16 {
        self.port
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrokerGroup {
    Hardware,
    Credentials,
}
pub struct BrokerConnection {
    pub stream: TcpStream,
    pub vm: String,
    pub run: Option<String>,
    pub generation: u64,
    pub guest: IpAddr,
    pub cancel: CancellationToken,
}
pub trait BrokerHandler: Send + Sync {
    /// Return only after cancellation has closed and drained this connection's backend work.
    fn serve(&self, connection: BrokerConnection) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

impl EgressManager {
    /// Close broker admission and drain sockets while retaining their bound listener ports.
    pub async fn fence_brokers(&self, id: &str) -> Result<()> {
        self.fence_broker_group(id, None).await
    }
    pub async fn fence_broker_group(&self, id: &str, group: Option<BrokerGroup>) -> Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        let _mutation = self.inner.mutation.lock().await;
        let routes = self
            .inner
            .shared
            .state
            .read()
            .await
            .registrations
            .get(id)
            .map(|entry| {
                entry
                    .brokers
                    .iter()
                    .filter(|route| group.is_none_or(|group| route.group == group))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for route in &routes {
            route.cancel.cancel();
            route.tasks.close();
        }
        for route in routes {
            route.tasks.wait().await;
        }
        Ok(())
    }

    /// Stages all family listeners before exposing host-authorized routes; ordinary egress survives.
    pub async fn replace_brokers(
        &self,
        id: &str,
        identity: firemage_wire::NetworkIdentity,
        routes: Vec<BrokerRoute>,
    ) -> Result<()> {
        let _mutation = self.inner.mutation.lock().await;
        self.replace_brokers_locked(id, identity, routes).await
    }
    pub async fn replace_broker_group(
        &self,
        id: &str,
        identity: firemage_wire::NetworkIdentity,
        group: BrokerGroup,
        mut routes: Vec<BrokerRoute>,
    ) -> Result<Vec<u16>> {
        let _mutation = self.inner.mutation.lock().await;
        anyhow::ensure!(
            routes.iter().all(|route| route.group == group),
            "broker group mismatch"
        );
        if let Some(entry) = self.inner.shared.state.read().await.registrations.get(id) {
            routes.extend(
                entry
                    .brokers
                    .iter()
                    .filter(|route| route.group != group)
                    .cloned(),
            );
        }
        let ports = routes.iter().map(|route| route.port).collect();
        self.replace_brokers_locked(id, identity, routes).await?;
        Ok(ports)
    }
    pub async fn remove_broker_group(&self, id: &str, group: BrokerGroup) -> Result<Vec<u16>> {
        let _mutation = self.inner.mutation.lock().await;
        let (identity, routes) = {
            let state = self.inner.shared.state.read().await;
            let Some(entry) = state.registrations.get(id) else {
                return Ok(Vec::new());
            };
            (
                entry.identity.clone(),
                entry
                    .brokers
                    .iter()
                    .filter(|route| route.group != group)
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        };
        let ports = routes.iter().map(|route| route.port).collect();
        self.replace_brokers_locked(id, identity, routes).await?;
        Ok(ports)
    }
    pub async fn broker_ports_except(&self, id: &str, group: BrokerGroup) -> Vec<u16> {
        self.inner
            .shared
            .state
            .read()
            .await
            .registrations
            .get(id)
            .map(|entry| {
                entry
                    .brokers
                    .iter()
                    .filter(|route| route.group != group)
                    .map(|route| route.port)
                    .collect()
            })
            .unwrap_or_default()
    }
    async fn replace_brokers_locked(
        &self,
        id: &str,
        identity: firemage_wire::NetworkIdentity,
        routes: Vec<BrokerRoute>,
    ) -> Result<()> {
        firemage_wire::ensure_asset_id(id)?;
        anyhow::ensure!(routes.len() <= 64, "too many internal broker routes");
        let mut ports = std::collections::HashSet::new();
        anyhow::ensure!(
            !self.inner.shutdown.is_cancelled(),
            "egress manager is shut down"
        );
        let mut state = self.inner.shared.state.write().await;
        anyhow::ensure!(
            routes.iter().all(|route| {
                ports.insert(route.port)
                    && (!route.cancel.is_cancelled()
                        || state.registrations.get(id).is_some_and(|entry| {
                            entry.brokers.iter().any(|existing| {
                                existing.port == route.port
                                    && existing.group == route.group
                                    && existing.generation == route.generation
                                    && existing.run == route.run
                                    && TaskTracker::ptr_eq(&existing.tasks, &route.tasks)
                                    && Arc::ptr_eq(&existing.handler, &route.handler)
                            })
                        }))
            }),
            "duplicate port or revoked internal broker route"
        );
        broker_preflight::ensure_identity(&state, id, &identity, &ports)?;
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
        let retained = routes
            .iter()
            .map(|route| route.tasks.clone())
            .collect::<Vec<_>>();
        let previous = if let Some(entry) = state.registrations.get_mut(id) {
            std::mem::replace(&mut entry.brokers, routes)
        } else {
            state.registrations.insert(
                id.into(),
                Registration {
                    socks_budget: crate::socks::Budget::new(&EgressPolicy::default()),
                    identity,
                    policy: EgressPolicy::default(),
                    egress_enabled: false,
                    brokers: routes,
                    secrets: Arc::new(firemage_outbound::NoSecrets),
                    unix_grants: Vec::new(),
                    cancel: self.inner.shutdown.child_token(),
                    connections: Arc::new(Semaphore::new(128)),
                    tasks: TaskTracker::new(),
                },
            );
            Vec::new()
        };
        let previous = previous
            .into_iter()
            .filter(|route| {
                !retained
                    .iter()
                    .any(|tasks| TaskTracker::ptr_eq(tasks, &route.tasks))
            })
            .collect::<Vec<_>>();
        if state
            .registrations
            .get(id)
            .is_some_and(|entry| !entry.egress_enabled && entry.brokers.is_empty())
        {
            state.registrations.remove(id);
        }
        for route in &previous {
            route.cancel.cancel();
            route.tasks.close();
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
        let closed: Vec<_> = unused
            .into_iter()
            .filter_map(|key| state.listeners.remove(&key))
            .collect();
        for listener in &closed {
            listener.cancel.cancel();
        }
        drop(state);
        for route in previous {
            route.tasks.wait().await;
        }
        for listener in closed {
            let _ = listener.task.await;
        }
        Ok(())
    }
}
