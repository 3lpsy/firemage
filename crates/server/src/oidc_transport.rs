use crate::App;
use anyhow::Context;

pub(crate) struct OidcClient {
    http: reqwest::Client,
    route: firemage_runtime::OidcConnection,
    destination_ca: Option<String>,
}

impl OidcClient {
    pub(crate) async fn new(app: &App) -> anyhow::Result<Self> {
        let selected =
            app.runtime
                .config
                .oidc_outbound
                .clone()
                .unwrap_or(firemage_config::OidcOutbound {
                    connection: firemage_config::OutboundConnection::direct(),
                    owner: None,
                });
        let route = app.runtime.oidc_connection(&selected).await?;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none());
        let destination_ca = if let Some(path) = &app.runtime.config.oidc_ca_cert {
            anyhow::ensure!(
                tokio::fs::metadata(path).await?.len() <= 1024 * 1024,
                "OIDC CA certificate exceeds 1 MiB"
            );
            let pem = tokio::fs::read_to_string(path)
                .await
                .context("cannot read OIDC CA certificate")?;
            let certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .context("invalid OIDC CA certificate")?;
            anyhow::ensure!(
                !certificates.is_empty(),
                "invalid OIDC CA certificate: no PEM certificates"
            );
            for certificate in certificates {
                builder = builder.add_root_certificate(certificate);
            }
            Some(pem)
        } else {
            None
        };
        Ok(Self {
            http: builder.build()?,
            route,
            destination_ca,
        })
    }

    pub(crate) fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.http.get(url)
    }
    pub(crate) fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.http.post(url)
    }

    pub(crate) async fn ensure_authorized(&self) -> anyhow::Result<()> {
        self.route.ensure_authorized().await
    }

    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> anyhow::Result<reqwest::Response> {
        let response = self
            .route
            .send(request.build()?, self.destination_ca.as_deref())
            .await?;
        anyhow::ensure!(
            response.status().is_success(),
            "OIDC provider returned HTTP {}",
            response.status()
        );
        Ok(response)
    }
}

impl std::fmt::Debug for OidcClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("OidcClient").finish_non_exhaustive()
    }
}
