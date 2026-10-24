use crate::{ClientPolicy, PublicResolver, destination_targets, send_streaming};
use firemage_outbound_types::{DelegatedHosts, DestinationDns};
use firemage_request_signing::SecretResolver;
use reqwest::ResponseBuilderExt;
use std::sync::Arc;
use tokio::time::Instant;

#[async_trait::async_trait]
pub trait ConnectionAuthorizer: Send + Sync {
    async fn ensure_authorized(&self) -> anyhow::Result<()>;
}

/// An operation's route, credentials and deadline. Redirects use this same connection object.
#[derive(Clone)]
pub struct RoutedClient {
    policy: ClientPolicy,
    dns: DestinationDns,
    resolver: PublicResolver,
    delegated_hosts: DelegatedHosts,
    secrets: Arc<dyn SecretResolver>,
    authorizer: Arc<dyn ConnectionAuthorizer>,
    destination_ca: Option<String>,
    deadline: Instant,
    credential_deadline: Option<Instant>,
    cache_scope: String,
}

impl RoutedClient {
    pub fn new(
        policy: ClientPolicy,
        dns: DestinationDns,
        resolver: PublicResolver,
        delegated_hosts: DelegatedHosts,
        secrets: Arc<dyn SecretResolver>,
        authorizer: Arc<dyn ConnectionAuthorizer>,
        destination_ca: Option<String>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !policy.timeout.is_zero() && policy.timeout <= std::time::Duration::from_secs(3600),
            "invalid outbound timeout"
        );
        anyhow::ensure!(
            dns != DestinationDns::Proxy || policy.proxy.is_some(),
            "proxy DNS requires a proxy"
        );
        if let Some(ca) = &destination_ca {
            crate::transport::validate_ca_pem(ca)?;
        }
        let deadline = Instant::now() + policy.timeout;
        Ok(Self {
            policy,
            dns,
            resolver,
            delegated_hosts,
            secrets,
            authorizer,
            destination_ca,
            deadline,
            credential_deadline: None,
            cache_scope: String::new(),
        })
    }

    pub fn with_cache_scope(mut self, scope: String) -> Self {
        self.cache_scope = scope;
        self
    }

    pub fn cache_scope(&self) -> &str {
        &self.cache_scope
    }

    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = self.deadline.min(deadline);
        self.credential_deadline = Some(
            self.credential_deadline
                .map_or(deadline, |old| old.min(deadline)),
        );
        self
    }

    pub fn with_destination_resolver(mut self, resolver: PublicResolver) -> Self {
        self.resolver = resolver;
        self
    }

    pub async fn ensure_authorized(&self) -> anyhow::Result<()> {
        tokio::time::timeout_at(self.deadline, self.authorizer.ensure_authorized())
            .await
            .map_err(|_| anyhow::anyhow!("outbound operation deadline expired"))?
    }

    pub async fn execute(&self, request: reqwest::Request) -> anyhow::Result<reqwest::Response> {
        let work = async {
            self.ensure_authorized().await?;
            let host = request
                .url()
                .host_str()
                .ok_or_else(|| anyhow::anyhow!("outbound host missing"))?;
            let port = request
                .url()
                .port_or_known_default()
                .ok_or_else(|| anyhow::anyhow!("outbound port missing"))?;
            let targets =
                destination_targets(host, port, self.dns, &self.resolver, &self.delegated_hosts)
                    .await?;
            let response = send_streaming(
                request,
                &targets,
                &self.policy,
                self.secrets.as_ref(),
                self.destination_ca.as_deref(),
                self.deadline,
            )
            .await?;
            self.ensure_authorized().await?;
            Ok::<_, anyhow::Error>(response)
        };
        let response = self.watch(work).await?;
        let response_url = response.url().clone();
        let status = response.status();
        let version = response.version();
        let headers = response.headers().clone();
        let client = self.clone();
        let body = futures_util::stream::unfold(
            Some((response.bytes_stream(), client)),
            |state| async move {
                use futures_util::StreamExt;
                let (mut body, client) = state?;
                let next = client
                    .watch(async {
                        client.ensure_authorized().await?;
                        let next = body
                            .next()
                            .await
                            .transpose()
                            .map_err(|_| anyhow::anyhow!("outbound body failed"))?;
                        client.ensure_authorized().await?;
                        Ok(next)
                    })
                    .await;
                match next {
                    Ok(Some(bytes)) => Some((Ok(bytes), Some((body, client)))),
                    Ok(None) => None,
                    Err(error) => Some((Err(std::io::Error::other(error)), None)),
                }
            },
        );
        let mut response = hyper::Response::builder()
            .status(status)
            .url(response_url)
            .version(version)
            .body(reqwest::Body::wrap_stream(body))?;
        *response.headers_mut() = headers;
        Ok(reqwest::Response::from(response))
    }

    // Rechecks revisions while a connection or body read is blocked, cancelling stale work.
    async fn watch<T>(
        &self,
        work: impl std::future::Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        let monitor = async {
            let period = std::time::Duration::from_millis(500);
            let mut interval = tokio::time::interval_at(Instant::now() + period, period);
            loop {
                interval.tick().await;
                if let Err(error) = self.ensure_authorized().await {
                    return error;
                }
            }
        };
        // Keep polling work while authorization waits for resources it may already hold.
        tokio::select! {
            result = work => result,
            _ = tokio::time::sleep_until(self.deadline) => anyhow::bail!("outbound operation deadline expired"),
            error = monitor => Err(error),
        }
    }
}

struct CombinedAuthorization {
    route: Arc<dyn ConnectionAuthorizer>,
    source: Arc<dyn ConnectionAuthorizer>,
}
#[async_trait::async_trait]
impl ConnectionAuthorizer for CombinedAuthorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        self.route.ensure_authorized().await?;
        self.source.ensure_authorized().await
    }
}

impl RoutedClient {
    /// Adds the expected resource revision to this operation's route/credential authorization.
    pub fn with_authorizer(mut self, source: Arc<dyn ConnectionAuthorizer>) -> Self {
        self.authorizer = Arc::new(CombinedAuthorization {
            route: self.authorizer,
            source,
        });
        self
    }
}

#[path = "routed_stream.rs"]
mod stream;

#[cfg(test)]
#[path = "tests/routed_watch_tests.rs"]
mod watch_tests;
