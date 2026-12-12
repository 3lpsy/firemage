use firemage_request_signing::{ResolutionStamp, ResolvedSecrets, SecretResolver};
use std::sync::Arc;

/// Tracks all credentials used by one connection, including later HTTP signing operations.
#[derive(Clone)]
pub struct OperationSecrets {
    resolver: Arc<dyn SecretResolver>,
    stamp: Arc<tokio::sync::Mutex<Option<ResolutionStamp>>>,
}
impl OperationSecrets {
    pub async fn new(resolver: Arc<dyn SecretResolver>) -> anyhow::Result<Self> {
        let operation = Self {
            resolver,
            stamp: Default::default(),
        };
        operation.resolve_batch(&[]).await?;
        Ok(operation)
    }
    pub async fn ensure_authorized(&self) -> anyhow::Result<()> {
        let stamp = self.stamp.lock().await.clone();
        if let Some(stamp) = stamp {
            self.resolver.ensure_current(&stamp).await?;
        }
        Ok(())
    }
    pub async fn revoked(&self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(500));
        loop {
            interval.tick().await;
            if self.ensure_authorized().await.is_err() {
                return;
            }
        }
    }
    async fn capture(&self, stamp: &ResolutionStamp) -> anyhow::Result<()> {
        if stamp.dependencies.is_empty() {
            return Ok(());
        }
        let mut captured = self.stamp.lock().await;
        let Some(current) = captured.as_mut() else {
            *captured = Some(stamp.clone());
            return Ok(());
        };
        for dependency in &stamp.dependencies {
            if let Some(previous) = current.dependencies.iter().find(|previous| {
                previous.owner == dependency.owner
                    && previous.kind == dependency.kind
                    && previous.key == dependency.key
            }) {
                anyhow::ensure!(
                    previous == dependency,
                    "connection credential dependency changed"
                );
            } else {
                anyhow::ensure!(
                    current.dependencies.len() < 4096,
                    "connection credential dependency limit exceeded"
                );
                current.dependencies.push(dependency.clone());
            }
        }
        current.is_cacheable &= stamp.is_cacheable;
        current.expires_at = match (current.expires_at, stamp.expires_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Ok(())
    }
}
#[async_trait::async_trait]
impl SecretResolver for OperationSecrets {
    fn owned_resolver(&self) -> Option<Arc<dyn SecretResolver>> {
        Some(Arc::new(self.clone()))
    }
    async fn resolve_aws(
        &self,
        provider: &str,
    ) -> anyhow::Result<firemage_request_signing::ResolvedAwsSigning> {
        self.ensure_authorized().await?;
        let credentials = self.resolver.resolve_aws(provider).await?;
        self.capture(&credentials.stamp).await?;
        self.ensure_authorized().await?;
        Ok(credentials)
    }
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        Ok(firemage_request_signing::Secret::new(
            self.resolve_batch(&[name.to_owned()])
                .await?
                .value(name)?
                .to_owned(),
        ))
    }
    async fn resolve_batch(&self, names: &[String]) -> anyhow::Result<ResolvedSecrets> {
        self.ensure_authorized().await?;
        let batch = self.resolver.resolve_batch(names).await?;
        self.capture(&batch.stamp).await?;
        self.ensure_authorized().await?;
        Ok(batch)
    }
    async fn ensure_current(&self, stamp: &ResolutionStamp) -> anyhow::Result<()> {
        self.resolver.ensure_current(stamp).await
    }
}
