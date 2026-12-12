use firemage_request_signing::{ResolutionStamp, SecretResolver};
use std::sync::Arc;

pub(crate) struct CredentialAuthorization {
    pub(crate) secrets: Arc<dyn SecretResolver>,
    pub(crate) stamp: ResolutionStamp,
}
#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for CredentialAuthorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            self.stamp
                .expires_at
                .is_none_or(|deadline| deadline > std::time::Instant::now()),
            "storage credentials expired"
        );
        if self.stamp.dependencies.is_empty() {
            return Ok(());
        }
        self.secrets.ensure_current(&self.stamp).await
    }
}
