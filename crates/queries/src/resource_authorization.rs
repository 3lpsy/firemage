use firemage_orm::{credential_providers, secrets, upstream_proxies};
use sea_orm::ConnectionTrait;

/// Captured database authority checked under the catalog writer reservation.
#[derive(Clone)]
pub struct ResourceAuthorization {
    pub owner: String,
    pub refresh_generation: u64,
    pub expires_at: Option<std::time::Instant>,
    pub is_local: bool,
    pub proxy: Option<upstream_proxies::Model>,
    pub proxy_dependencies: Vec<upstream_proxies::Model>,
    pub secrets: Vec<secrets::Model>,
    pub providers: Vec<credential_providers::Model>,
}
impl ResourceAuthorization {
    pub async fn ensure_current(&self, db: &impl ConnectionTrait) -> anyhow::Result<()> {
        crate::reserve_secret_graph(db, &self.owner).await?;
        firemage_errors::ensure_state!(
            crate::secret_refresh_generation(db, &self.owner).await? == self.refresh_generation,
            "resource secrets refreshed before publication"
        );
        firemage_errors::ensure_state!(
            self.expires_at
                .is_none_or(|deadline| deadline > std::time::Instant::now()),
            "resource credentials expired before publication"
        );
        let owner = crate::user(db, &self.owner).await?;
        firemage_errors::ensure_state!(
            !owner.disabled || self.is_local && self.owner == crate::DIRECT_OWNER_ID,
            "resource owner cannot authorize publication"
        );
        if let Some(proxy) = &self.proxy {
            firemage_errors::ensure_state!(
                crate::upstream_proxy(db, &self.owner, &proxy.id).await? == *proxy,
                "resource proxy changed before publication"
            );
        }
        for proxy in &self.proxy_dependencies {
            firemage_errors::ensure_state!(
                crate::upstream_proxy(db, &self.owner, &proxy.id).await? == *proxy,
                "resource dependency proxy changed before publication"
            );
        }
        for secret in &self.secrets {
            firemage_errors::ensure_state!(
                secret.owner_id == self.owner
                    && crate::secret(db, &self.owner, &secret.name).await? == *secret,
                "resource secret changed before publication"
            );
        }
        for provider in &self.providers {
            firemage_errors::ensure_state!(
                provider.owner_id == self.owner
                    && crate::credential_provider(db, &self.owner, &provider.id).await?
                        == *provider,
                "resource provider changed before publication"
            );
        }
        Ok(())
    }
}
