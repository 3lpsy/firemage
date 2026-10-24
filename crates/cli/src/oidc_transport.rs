use crate::client_transport::{ProxySecrets, load_secrets};
use firemage_outbound::{ClientPolicy, transport::Target};

pub(crate) struct OidcHttp {
    http: reqwest::Client,
    policy: ClientPolicy,
    secrets: ProxySecrets,
    ca: Option<String>,
}

impl OidcHttp {
    pub(crate) fn new(config: &firemage_config::Client) -> anyhow::Result<Self> {
        anyhow::ensure!(
            config.upstream.is_none() || config.client_oidc.is_some(),
            "OIDC previously shared the API proxy; choose client_oidc explicitly, copying the local proxy or using an empty table for Direct"
        );
        let settings = config.client_oidc.clone().unwrap_or_default();
        if let Some(proxy) = &settings.proxy {
            proxy.validate()?;
        }
        let ca = match settings.ca_cert {
            Some(path) => {
                anyhow::ensure!(
                    std::fs::metadata(&path)?.len() <= 1024 * 1024,
                    "OIDC CA file exceeds 1 MiB"
                );
                let pem = std::fs::read_to_string(path)?;
                firemage_outbound::transport::validate_ca_pem(&pem)?;
                Some(pem)
            }
            None => None,
        };
        Ok(Self {
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            policy: ClientPolicy {
                require_proxy: settings.proxy.is_some(),
                proxy: settings.proxy,
                timeout: std::time::Duration::from_secs(60),
                ..Default::default()
            },
            secrets: load_secrets(config.upstream_secrets.as_deref())?,
            ca,
        })
    }

    pub(crate) fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.http.post(url)
    }

    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        tokio::time::timeout(self.policy.timeout, async {
            let request = request.build()?;
            let url = request.url();
            anyhow::ensure!(
                url.scheme() == "https"
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none(),
                "OIDC endpoints must use HTTPS without credentials"
            );
            let host = url
                .host_str()
                .ok_or_else(|| anyhow::anyhow!("OIDC host missing"))?
                .trim_matches(['[', ']']);
            let port = url
                .port_or_known_default()
                .ok_or_else(|| anyhow::anyhow!("OIDC port missing"))?;
            let target = if self
                .policy
                .proxy
                .as_ref()
                .is_some_and(|proxy| proxy.dns == firemage_config::DestinationDns::Proxy)
            {
                Target::Name(host.into(), port)
            } else {
                let address = tokio::net::lookup_host((host, port))
                    .await?
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("OIDC destination has no addresses"))?;
                Target::Address(address)
            };
            firemage_outbound::send_target(
                request,
                &target,
                &self.policy,
                &self.secrets,
                self.ca.as_deref(),
                131072,
            )
            .await
        })
        .await
        .map_err(|_| anyhow::anyhow!("OIDC request timed out"))?
    }
}

#[cfg(test)]
#[path = "tests/oidc_transport_tests.rs"]
mod tests;
