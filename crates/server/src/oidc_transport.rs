use crate::App;
use anyhow::Context;
use firemage_trace_context::{Operation, Unit, note_peer, note_status, note_upstream_code};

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

    /// Sends one request to the provider and reads its bounded JSON answer, as the unit `op`.
    pub(crate) async fn fetch<T: serde::de::DeserializeOwned>(
        &self,
        op: Operation,
        request: reqwest::RequestBuilder,
    ) -> anyhow::Result<T> {
        let request = request.build()?;
        // A transport error names the provider's URL.
        Unit::new(op)
            .run_reported(
                async {
                    if let Some(host) = request.url().host_str() {
                        note_peer(host, Some(request.url().path()));
                    }
                    let response = self
                        .route
                        .send(request, self.destination_ca.as_deref())
                        .await?;
                    let status = response.status();
                    note_status(status.as_u16());
                    if !status.is_success() {
                        // The OAuth `error` code says why; the description may quote what was sent.
                        if let Ok(body) =
                            crate::oidc::bounded_json::<serde_json::Value>(response).await
                            && let Some(code) = body["error"].as_str()
                        {
                            note_upstream_code(code);
                        }
                        return Err(firemage_errors::upstream!(
                            "OIDC provider returned HTTP {status}"
                        ));
                    }
                    crate::oidc::bounded_json(response).await
                },
                |_| "openid request failed",
            )
            .await
    }
}

impl std::fmt::Debug for OidcClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("OidcClient").finish_non_exhaustive()
    }
}
