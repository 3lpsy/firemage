use super::Registry;
use reqwest::{Method, StatusCode, header::HeaderMap};
use url::Url;

/// What a manifest HEAD returned. Only `confirmed` turns it into evidence of access.
pub(super) struct Head {
    status: StatusCode,
    digest: Option<String>,
    /// Credentials went out after the registry refused the same HEAD without them.
    challenged: bool,
}

impl Head {
    /// The digest named by a 200 the registry gave only after refusing the bare HEAD. An open
    /// HEAD route would accept any token, so it, like a 200 without the header, needs a GET.
    pub(super) fn confirmed(&self) -> Option<&str> {
        let digest = self.digest.as_deref()?;
        (self.status == StatusCode::OK && self.challenged && super::ensure_digest(digest).is_ok())
            .then_some(digest)
    }
}

impl Registry {
    /// HEADs `url` without credentials, then with them after a 401; no redirects. Only connection
    /// failures are errors; a refused or unsupported HEAD, such as a 501, leaves the caller to GET.
    pub(super) async fn head(&mut self, url: &Url) -> anyhow::Result<Head> {
        firemage_trace_context::Unit::new(firemage_trace_context::Operation::RegistryManifest)
            .run_reported(self.head_manifest(url), |_| super::client::REGISTRY_FAILED)
            .await
    }

    async fn head_manifest(&mut self, url: &Url) -> anyhow::Result<Head> {
        let mut response = self.request(Method::HEAD, url, false).await?;
        let challenged = response.status() == StatusCode::UNAUTHORIZED;
        // A challenge this client cannot answer here is left for the GET to report.
        if challenged && self.ensure_authorization(response.headers()).await.is_ok() {
            response = self.request(Method::HEAD, url, true).await?;
        }
        Ok(Head {
            status: response.status(),
            digest: response
                .headers()
                .get("docker-content-digest")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            challenged: challenged && self.authorization.is_some(),
        })
    }

    /// Credentials already held, such as a configured bearer token, answer the challenge;
    /// otherwise it is negotiated.
    async fn ensure_authorization(&mut self, headers: &HeaderMap) -> anyhow::Result<()> {
        if self.authorization.is_some() {
            return Ok(());
        }
        self.authenticate(headers).await
    }
}
