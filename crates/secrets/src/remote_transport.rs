use firemage_outbound::{ClientPolicy, PublicResolver};
use firemage_request_signing::ResolvedSecrets;
use firemage_wire::{DelegatedHosts, DestinationDns};

pub struct VaultRequest {
    /// Names the selected proxy may resolve, matched against the host grants for this request.
    pub delegated_hosts: DelegatedHosts,
    pub url: url::Url,
    pub token: firemage_redact::Secret<String>,
    pub namespace: Option<String>,
    pub destination_ca: Option<firemage_redact::Secret<String>>,
    pub policy: ClientPolicy,
    pub dns: DestinationDns,
    pub credentials: ResolvedSecrets,
}

#[async_trait::async_trait]
pub trait VaultTransport: Send + Sync {
    async fn read(&self, request: VaultRequest) -> anyhow::Result<serde_json::Value>;
}

/// Private-host authorization is injected when the daemon or direct runtime opens its store.
pub struct VaultHttpTransport {
    private_hosts: Vec<String>,
}

impl VaultHttpTransport {
    pub fn new(private_hosts: Vec<String>) -> Self {
        Self { private_hosts }
    }
}

#[async_trait::async_trait]
impl VaultTransport for VaultHttpTransport {
    async fn read(&self, request: VaultRequest) -> anyhow::Result<serde_json::Value> {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let host = request
                .url
                .host_str()
                .ok_or_else(|| anyhow::anyhow!("Vault host missing"))?;
            let port = request
                .url
                .port_or_known_default()
                .ok_or_else(|| anyhow::anyhow!("Vault port missing"))?;
            let targets = firemage_outbound::destination_targets(
                host,
                port,
                request.dns,
                &PublicResolver::new(&self.private_hosts),
                &request.delegated_hosts,
            )
            .await?;
            let target = targets
                .first()
                .ok_or_else(|| anyhow::anyhow!("Vault destination has no addresses"))?;
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()?;
            let mut token = reqwest::header::HeaderValue::from_str(request.token.expose())
                .map_err(|_| anyhow::anyhow!("Vault token is not a valid HTTP credential"))?;
            token.set_sensitive(true);
            let mut outgoing = client.get(request.url).header("X-Vault-Token", token);
            if let Some(namespace) = request.namespace {
                outgoing = outgoing.header("X-Vault-Namespace", namespace);
            }
            let response = firemage_outbound::send_target(
                outgoing.build()?,
                target,
                &request.policy,
                &request.credentials,
                request
                    .destination_ca
                    .as_ref()
                    .map(|value| value.expose().as_str()),
                131072,
            )
            .await?;
            match response.status().as_u16() {
                200 => {}
                403 => anyhow::bail!("Vault denied the secret read; check the token and policy"),
                404 => anyhow::bail!("Vault secret or version was not found"),
                300..=399 => anyhow::bail!("Vault redirects are not allowed"),
                status => anyhow::bail!("Vault returned HTTP {status}"),
            }
            response
                .json()
                .await
                .map_err(|_| anyhow::anyhow!("Vault returned invalid JSON"))
        })
        .await
        .map_err(|_| anyhow::anyhow!("Vault secret read timed out"))?
    }
}
