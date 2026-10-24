use firemage_svcmap::ServiceMapDefinition;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, sync::Arc};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type BoxStream = Box<dyn Stream>;
#[async_trait::async_trait]
pub trait Connector: Send + Sync {
    async fn connect(&self, route_id: &str, connection_id: u64) -> io::Result<BoxStream>;
    fn release(&self, connection_id: u64);
}
pub trait EventSink: Send + Sync {
    fn observe(&self, event: ServiceObservation);
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceObservation {
    pub client_address: Option<std::net::SocketAddr>,
    pub hostname: Option<String>,
    pub connection_id: u64,
    pub route_id: String,
    pub protocol: ServiceProtocol,
    pub state: ServiceConnectionState,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub duration_ms: u64,
    pub termination: Option<ServiceTermination>,
    pub http: Option<ServiceHttpObservation>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceProtocol {
    Tcp,
    Udp,
    TlsPassthrough,
    TlsStream,
    Http,
    Websocket,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceConnectionState {
    Open,
    Closed,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceTermination {
    PeerEof,
    IoError,
    IdleTimeout,
    Cancelled,
    Limit,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceHttpObservation {
    pub method: String,
    pub hostname: String,
    pub path: String,
    pub status: u16,
}
/// Secret bytes are supplied once by the owner-scoped parent, never fetched by a worker.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct TlsMaterial {
    pub secrets: BTreeMap<String, String>,
}
pub struct ProxyConfig {
    pub record_client_addresses: bool,
    pub bandwidth: Arc<crate::Bandwidth>,
    pub definition: ServiceMapDefinition,
    pub tls: Arc<crate::PreparedTls>,
    pub connector: Arc<dyn Connector>,
    pub sink: Arc<dyn EventSink>,
    pub cancel: CancellationToken,
}
pub(crate) struct Lease {
    pub connector: Arc<dyn Connector>,
    pub id: u64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.connector.release(self.id);
    }
}
