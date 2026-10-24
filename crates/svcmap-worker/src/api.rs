use firemage_svcmap::ServiceMapDefinition;
pub use firemage_svcmap_proxy::{
    ServiceConnectionState, ServiceHttpObservation, ServiceObservation, ServiceProtocol,
    ServiceTermination, TlsMaterial,
};
use serde::{Deserialize, Serialize};
use std::{io, net::TcpStream};
#[derive(Clone, Serialize, Deserialize)]
pub struct WorkerConfig {
    pub definition: ServiceMapDefinition,
    pub generation: u64,
    pub material: TlsMaterial,
    pub record_client_addresses: bool,
    pub resources: firemage_svcmap::ServiceWorkerLimits,
    pub uid: u32,
    pub gid: u32,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum DatagramDirection {
    ToGuest,
    ToClient,
}
#[async_trait::async_trait]
pub trait Broker: Send + Sync + 'static {
    async fn connect(
        &self,
        route_id: &str,
        generation: u64,
        connection_id: u64,
    ) -> io::Result<TcpStream>;
    fn release(&self, connection_id: u64);
    fn observe(&self, event: ServiceObservation);
}
