use firemage_egress_policy::UpstreamProxy;
use firemage_request_signing::{ResolutionStamp, SecretResolver};
use std::sync::Arc;

#[derive(Clone)]
pub struct CredentialLease {
    inner: Arc<LeaseState>,
}
struct LeaseState {
    resolver: Arc<dyn SecretResolver>,
    stamp: ResolutionStamp,
}
impl CredentialLease {
    pub fn expires_at(&self) -> Option<std::time::Instant> {
        self.inner.stamp.expires_at
    }
    pub async fn ensure_current(&self) -> anyhow::Result<()> {
        self.inner.resolver.ensure_current(&self.inner.stamp).await
    }
    pub async fn revoked(&self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(500));
        loop {
            interval.tick().await;
            if self.ensure_current().await.is_err() {
                return;
            }
        }
    }
}

pub struct ProxyCredentials {
    pub proxy: UpstreamProxy,
    pub username: Option<String>,
    pub password: Option<String>,
    pub lease: Option<CredentialLease>,
}

/// Proxy authentication and trust come from one document snapshot with a retained lease.
pub async fn resolve_proxy_credentials(
    proxy: &UpstreamProxy,
    resolver: &dyn SecretResolver,
) -> anyhow::Result<ProxyCredentials> {
    let mut names: Vec<_> = proxy
        .username
        .iter()
        .chain(proxy.password.iter())
        .filter_map(|source| source.secret_name())
        .chain(proxy.ca_secret.as_deref())
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    let batch = resolver.resolve_batch(&names).await?;
    let username = match &proxy.username {
        Some(source) => Some(firemage_request_signing::resolve(source, &batch).await?),
        None => None,
    };
    let password = match &proxy.password {
        Some(source) => Some(firemage_request_signing::resolve(source, &batch).await?),
        None => None,
    };
    if let (Some(username), Some(password)) = (&username, &password) {
        anyhow::ensure!(
            username.len() <= 255
                && password.len() <= 4096
                && !username.chars().any(char::is_control)
                && !password.chars().any(char::is_control),
            "invalid proxy credentials"
        );
    }
    let mut proxy = proxy.clone();
    if let Some(name) = &proxy.ca_secret {
        proxy.ca_pem = Some(batch.value(name)?.to_owned());
    }
    let lease = if batch.stamp.dependencies.is_empty() {
        None
    } else {
        resolver.ensure_current(&batch.stamp).await?;
        Some(CredentialLease {
            inner: Arc::new(LeaseState {
                resolver: resolver.owned_resolver().ok_or_else(|| {
                    anyhow::anyhow!("proxy credentials require an owned dependency resolver")
                })?,
                stamp: batch.stamp,
            }),
        })
    };
    Ok(ProxyCredentials {
        proxy,
        username,
        password,
        lease,
    })
}
