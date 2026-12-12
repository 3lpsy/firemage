use crate::Runtime;
use firemage_request_signing::{
    DependencyKind, DependencyRevision, ResolutionStamp, ResolvedAwsSigning, ResolvedSecrets,
    SecretResolver,
};
use std::{
    sync::Arc,
    time::{Instant, SystemTime},
};

#[derive(Clone)]
struct EgressSecrets {
    runtime: Runtime,
    owner: String,
    secrets: firemage_secrets::ScopedSecrets,
    aws: Arc<firemage_credentials::Resolver>,
}
impl Runtime {
    pub(crate) async fn egress_secrets(
        &self,
        owner: &str,
    ) -> anyhow::Result<Arc<dyn SecretResolver>> {
        Ok(Arc::new(EgressSecrets {
            runtime: self.clone(),
            owner: owner.into(),
            secrets: self.secrets().await?.scoped(owner.into()),
            aws: Arc::new(self.credentials_resolver(owner)?),
        }))
    }
}
#[async_trait::async_trait]
impl SecretResolver for EgressSecrets {
    fn owned_resolver(&self) -> Option<Arc<dyn SecretResolver>> {
        Some(Arc::new(self.clone()))
    }
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        self.secrets.resolve(name).await
    }
    async fn resolve_batch(&self, names: &[String]) -> anyhow::Result<ResolvedSecrets> {
        self.secrets.resolve_batch(names).await
    }
    async fn ensure_current(&self, stamp: &ResolutionStamp) -> anyhow::Result<()> {
        self.secrets.ensure_current(stamp).await
    }
    async fn resolve_aws(&self, provider: &str) -> anyhow::Result<ResolvedAwsSigning> {
        let row =
            firemage_queries::credential_provider(&self.runtime.db, &self.owner, provider).await?;
        let source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_valid!(
            source.is_aws_provider(),
            "selected provider does not produce AWS credentials"
        );
        self.runtime
            .validate_provider_source(&self.owner, &source)
            .await?;
        let baseline = self.secrets.resolve_batch(&[]).await?;
        let resolved = self.aws.resolve_with_stamp(&source, &self.secrets).await?;
        resolved.credentials.ensure_valid()?;
        let mut stamp = resolved.stamp.unwrap_or(baseline.stamp);
        stamp.dependencies.push(DependencyRevision {
            owner: self.owner.clone(),
            kind: DependencyKind::Provider,
            key: row.id.clone(),
            revision: u64::try_from(row.revision)?,
            incarnation: row.id,
        });
        if let Some(expires) = resolved.credentials.expires_at {
            let remaining = expires
                .duration_since(SystemTime::now())
                .map_err(|_| anyhow::anyhow!("AWS credentials expired"))?;
            let deadline = Instant::now() + remaining;
            stamp.expires_at = Some(
                stamp
                    .expires_at
                    .map_or(deadline, |current| current.min(deadline)),
            );
        }
        self.ensure_current(&stamp).await?;
        Ok(ResolvedAwsSigning {
            access_key: firemage_redact::Secret::new(resolved.credentials.access_key),
            secret_key: firemage_redact::Secret::new(resolved.credentials.secret_key),
            session_token: resolved
                .credentials
                .session_token
                .map(firemage_redact::Secret::new),
            stamp,
        })
    }
}

#[cfg(test)]
mod tests;
