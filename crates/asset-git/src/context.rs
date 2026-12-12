use std::sync::Arc;

#[async_trait::async_trait]
pub trait HostTrust: Send + Sync {
    async fn ensure_host_key(&self, host: &str, port: u16, key: &str) -> anyhow::Result<()>;
}

#[derive(Clone)]
pub struct FetchContext {
    pub client: firemage_outbound::RoutedClient,
    pub auth: firemage_wire_assets::AssetSourceAuth,
    pub secrets: firemage_request_signing::ResolvedSecrets,
    pub trust: Arc<dyn HostTrust>,
    pub maximum_bytes: u64,
    pub maximum_duration: std::time::Duration,
    /// Where the working checkout expands; it can reach `maximum_bytes`, so keep it off tmpfs.
    pub scratch_dir: std::path::PathBuf,
}
