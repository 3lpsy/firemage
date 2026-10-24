mod addresses;
pub use addresses::*;
mod host_addresses;
pub use host_addresses::is_host_address;
mod pinned;
mod unavailable;
pub use unavailable::{Unavailable, is_unavailable};
mod public;
pub use public::PublicResolver;
pub mod transport;
use firemage_egress_policy::UpstreamProxy;
use firemage_request_signing::SecretResolver;
pub use pinned::*;
use std::time::Duration;

/// Explicit routing. Environment proxies and redirects cannot change the selected route.
#[derive(Clone, Debug)]
pub struct ClientPolicy {
    pub proxy: Option<UpstreamProxy>,
    pub require_proxy: bool,
    pub timeout: Duration,
    pub resolved: std::collections::BTreeMap<String, Vec<std::net::SocketAddr>>,
}
impl Default for ClientPolicy {
    fn default() -> Self {
        Self {
            proxy: None,
            require_proxy: false,
            timeout: Duration::from_secs(60),
            resolved: Default::default(),
        }
    }
}

pub async fn client(
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
) -> anyhow::Result<reqwest::Client> {
    builder(policy, secrets)
        .await?
        .build()
        .map_err(|_| anyhow::anyhow!("outbound client setup failed"))
}

pub async fn builder(
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
) -> anyhow::Result<reqwest::ClientBuilder> {
    Ok(routed_builder(policy, secrets)
        .await?
        .timeout(policy.timeout))
}

/// Configures routing and connection limits; callers choose their operation deadline.
pub async fn routed_builder(
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
) -> anyhow::Result<reqwest::ClientBuilder> {
    anyhow::ensure!(
        !policy.require_proxy || policy.proxy.is_some(),
        "an upstream proxy is required"
    );
    anyhow::ensure!(
        !policy.timeout.is_zero() && policy.timeout <= Duration::from_secs(3600),
        "invalid outbound timeout"
    );
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10));
    for (host, addresses) in &policy.resolved {
        anyhow::ensure!(
            !addresses.is_empty(),
            "outbound destination has no addresses"
        );
        builder = builder.resolve_to_addrs(host, addresses);
    }
    if let Some(config) = &policy.proxy {
        config.validate()?;
        let proxy_url = config.url.replacen("socks5://", "socks5h://", 1);
        let mut proxy = reqwest::Proxy::all(&proxy_url)
            .map_err(|_| anyhow::anyhow!("invalid upstream proxy"))?;
        if let (Some(username), Some(password)) = (&config.username, &config.password) {
            let username = firemage_request_signing::resolve(username, secrets)
                .await
                .map_err(|_| anyhow::anyhow!("upstream proxy credentials unavailable"))?;
            let password = firemage_request_signing::resolve(password, secrets)
                .await
                .map_err(|_| anyhow::anyhow!("upstream proxy credentials unavailable"))?;
            anyhow::ensure!(
                username.len() <= 255
                    && password.len() <= 4096
                    && !username.chars().any(char::is_control)
                    && !password.chars().any(char::is_control),
                "invalid proxy credentials"
            );
            proxy = proxy.basic_auth(&username, &password);
        }
        if let Some(pem) = &config.ca_pem {
            let certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .map_err(|_| anyhow::anyhow!("invalid upstream CA certificate"))?;
            anyhow::ensure!(!certificates.is_empty(), "empty upstream CA certificate");
            for certificate in certificates {
                builder = builder.add_root_certificate(certificate);
            }
        }
        builder = builder.proxy(proxy);
    }
    Ok(builder)
}

/// Metadata requests are host-local and must never pass through an upstream proxy.
pub fn metadata_client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| anyhow::anyhow!("metadata client setup failed"))
}

#[cfg(test)]
mod tests;

pub struct NoSecrets;
#[async_trait::async_trait]
impl SecretResolver for NoSecrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<String> {
        anyhow::bail!("no secret resolver was configured for outbound requests")
    }
}

mod request;
pub use request::send_target;

mod streaming;
pub use streaming::send_streaming;

mod dns;
pub use dns::destination_targets;

mod routed;
pub use firemage_outbound_types::DelegatedHosts;
mod failure;
pub use failure::OutboundFailure;
pub use routed::{ConnectionAuthorizer, RoutedClient};

#[cfg(test)]
#[path = "tests/routed_tests.rs"]
mod routed_tests;

mod proxy_credentials;
pub use proxy_credentials::*;

mod operation_secrets;
pub use operation_secrets::OperationSecrets;
