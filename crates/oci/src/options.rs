use url::Url;

#[derive(Clone, Default)]
pub enum RegistryCredentials {
    #[default]
    Anonymous,
    Basic {
        username: String,
        password: String,
    },
    Bearer {
        token: String,
    },
}

#[derive(Clone, Default)]
pub struct RegistryOptions {
    /// Caller-built transport carries explicit upstream routing and any registry CA.
    pub http_client: Option<reqwest::Client>,
    /// Explicit resource transport, reused for registry, token, CDN and asset requests.
    pub routed_client: Option<firemage_outbound::RoutedClient>,
    pub credentials: RegistryCredentials,
    /// Exact additional HTTPS token endpoint trusted to receive registry credentials.
    pub token_realm: Option<String>,
    pub ca_pem: Option<String>,
    /// Checked on the registry origin and every redirect hop; `None` when a proxy routes instead.
    pub public_only: Option<firemage_outbound::PublicResolver>,
    /// The host's shared layer cache; `None` keeps a private one inside the pull's staging.
    pub cache: Option<crate::Cache>,
}

impl RegistryOptions {
    /// Refuses a private literal-IP host unless allowlisted; names are checked at resolution.
    pub fn ensure_destination(&self, url: &Url) -> anyhow::Result<()> {
        match &self.public_only {
            Some(resolver) => resolver.ensure_url(url),
            None => Ok(()),
        }
    }
    pub async fn execute(
        &self,
        client: &reqwest::Client,
        request: reqwest::Request,
    ) -> anyhow::Result<reqwest::Response> {
        match &self.routed_client {
            // Bound caller future sizes across nested registry authentication and VM preparation.
            Some(route) => Box::pin(route.execute(request)).await,
            None => client
                .execute(request)
                .await
                .map_err(|_| firemage_errors::upstream!("resource connection failed")),
        }
    }

    pub async fn ensure_authorized(&self) -> anyhow::Result<()> {
        if let Some(client) = &self.routed_client {
            client.ensure_authorized().await?;
        }
        Ok(())
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        match &self.credentials {
            RegistryCredentials::Anonymous => {}
            RegistryCredentials::Basic { username, password } => {
                firemage_errors::ensure_valid!(
                    !username.contains(':') && is_valid_secret(username, 256),
                    "invalid registry username"
                );
                firemage_errors::ensure_valid!(
                    is_valid_secret(password, 65536),
                    "invalid registry password"
                );
            }
            RegistryCredentials::Bearer { token } => {
                firemage_errors::ensure_valid!(
                    !token.is_empty()
                        && token.len() <= 16384
                        && token.bytes().all(|b| b.is_ascii_graphic()),
                    "invalid registry bearer token"
                );
            }
        }
        if let Some(realm) = &self.token_realm {
            let url = https_url(realm)?;
            firemage_errors::ensure_valid!(
                url.query().is_none(),
                "registry token realm must not contain a query"
            );
        }
        if let Some(pem) = &self.ca_pem {
            firemage_errors::ensure_valid!(pem.len() <= 65536, "registry CA exceeds 64 KiB");
        }
        Ok(())
    }
}

fn is_valid_secret(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

pub(crate) fn https_url(value: &str) -> anyhow::Result<Url> {
    firemage_errors::ensure_valid!(value.len() <= 8192, "registry URL is too long");
    let url = Url::parse(value).map_err(|_| firemage_errors::invalid!("invalid registry URL"))?;
    firemage_errors::ensure_valid!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "registry URLs must use HTTPS without userinfo or fragments"
    );
    Ok(url)
}
