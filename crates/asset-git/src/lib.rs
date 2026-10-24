//! Git fetches use authorized routes; only local object and checkout operations reach libgit2.
mod archive;
mod checkout_files;
mod failure;
mod fetch;
mod gitmodules;
mod http;
mod pack;
mod ssh;
mod transport;
pub use fetch::{GitCheckout, fetch};
use std::sync::Arc;

#[async_trait::async_trait]
pub trait HostTrust: Send + Sync {
    async fn ensure_host_key(&self, host: &str, port: u16, key: &str) -> anyhow::Result<()>;
}

#[derive(Clone)]
pub struct FetchContext {
    pub client: firemage_outbound::RoutedClient,
    pub auth: firemage_wire::AssetSourceAuth,
    pub secrets: firemage_request_signing::ResolvedSecrets,
    pub trust: Arc<dyn HostTrust>,
    pub maximum_bytes: u64,
    pub maximum_duration: std::time::Duration,
}
