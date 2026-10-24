use firemage_outbound::transport::Stream;
use firemage_wire::HttpsClientIdentity;
use std::{future::Future, pin::Pin};

pub struct ClientIdentityRequest {
    pub vm: String,
    pub credential: HttpsClientIdentity,
    pub host: String,
    pub port: u16,
    pub cancel: tokio_util::sync::CancellationToken,
}
pub trait ClientIdentityConnector: Send + Sync {
    fn connect(
        &self,
        request: ClientIdentityRequest,
        stream: Stream,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>>;
}
