use anyhow::Result;
use firemage_outbound::transport::UdpPortPool;
use std::{future::Future, pin::Pin, sync::Arc};
use tokio::{net::UdpSocket, sync::Semaphore};

pub type GrantFuture<'a> = Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

/// The runtime installs ownership-checked gateway rules; protocol fixtures supply an isolated adapter.
pub trait SocksUdpGrants: Send + Sync {
    fn set<'a>(
        &'a self,
        vm: &'a str,
        lease: &'a str,
        socket: Arc<UdpSocket>,
        guest_port: u16,
    ) -> GrantFuture<'a>;
    fn revoke<'a>(&'a self, vm: &'a str, lease: &'a str) -> GrantFuture<'a>;
}

pub(crate) struct UdpResources {
    pub checks: super::capability::Checks,
    pub packets: Arc<Semaphore>,
    pub gateways: UdpPortPool,
    pub children: UdpPortPool,
    pub grants: std::sync::OnceLock<Arc<dyn SocksUdpGrants>>,
}
impl UdpResources {
    pub fn new() -> Result<Self> {
        Ok(Self {
            checks: Default::default(),
            packets: Arc::new(Semaphore::new(512)),
            gateways: UdpPortPool::new(40000, 41999, 1024)?,
            children: UdpPortPool::new(42000, 49999, 4096)?,
            grants: Default::default(),
        })
    }
}

#[derive(Clone)]
pub(crate) struct Budget {
    pub connections: Arc<Semaphore>,
    pub associations: Arc<Semaphore>,
}
impl Budget {
    pub fn new(policy: &firemage_egress_policy::EgressPolicy) -> Self {
        let limits = policy
            .socks_listener
            .as_ref()
            .map(|listener| listener.limits.clone())
            .unwrap_or_default();
        Self {
            connections: Arc::new(Semaphore::new(limits.connections.into())),
            associations: Arc::new(Semaphore::new(limits.associations.into())),
        }
    }
}
