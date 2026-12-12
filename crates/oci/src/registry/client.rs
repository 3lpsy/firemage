use crate::{RegistryCredentials, RegistryOptions, options::https_url};
use firemage_errors::ExpectedContext;
use oci_spec::distribution::Reference;
use reqwest::{Client, Method, Response, header};
use url::Url;

/// The closing line of a failed registry call: its error can name the repository or a URL.
pub(super) const REGISTRY_FAILED: &str = "registry request failed";

pub(crate) struct Registry {
    pub(super) client: Client,
    pub(super) reference: Reference,
    pub(super) origin: Url,
    pub(super) options: RegistryOptions,
    pub(super) authorization: Option<header::HeaderValue>,
}

impl Registry {
    pub(crate) fn new(image: &str, options: &RegistryOptions) -> anyhow::Result<Self> {
        options.validate()?;
        firemage_errors::ensure_valid!(image.len() <= 2048, "OCI image reference is too long");
        let reference: Reference = image
            .parse()
            .context_invalid("invalid OCI image reference")?;
        if let Some(digest) = reference.digest() {
            super::ensure_digest(digest)?;
        }
        let origin = https_url(&format!("https://{}/", reference.resolve_registry()))?;
        options.ensure_destination(&origin)?;
        let mut builder = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(30))
            .timeout(std::time::Duration::from_secs(600))
            .user_agent(concat!("firemage/", env!("CARGO_PKG_VERSION")));
        if let Some(pem) = &options.ca_pem {
            let certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .map_err(|_| firemage_errors::invalid!("invalid registry CA certificate"))?;
            firemage_errors::ensure_valid!(!certificates.is_empty(), "registry CA bundle is empty");
            for cert in certificates {
                builder = builder.add_root_certificate(cert);
            }
        }
        let authorization = match &options.credentials {
            RegistryCredentials::Bearer { token } => Some(super::auth::bearer(token)?),
            _ => None,
        };
        Ok(Self {
            client: match &options.http_client {
                Some(client) => client.clone(),
                None => builder.build()?,
            },
            reference,
            origin,
            options: options.clone(),
            authorization,
        })
    }

    pub(super) fn url(&self, kind: &str, digest: &str) -> anyhow::Result<Url> {
        super::ensure_digest(digest)?;
        Ok(self.origin.join(&format!(
            "v2/{}/{kind}/{digest}",
            self.reference.repository()
        ))?)
    }

    pub(super) fn tag_url(&self, tag: &str) -> anyhow::Result<Url> {
        firemage_errors::ensure_valid!(
            !tag.is_empty()
                && tag.len() <= 128
                && (tag.as_bytes()[0].is_ascii_alphanumeric() || tag.starts_with('_'))
                && tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)),
            "invalid OCI tag"
        );
        Ok(self.origin.join(&format!(
            "v2/{}/manifests/{tag}",
            self.reference.repository()
        ))?)
    }

    pub(super) async fn get(&mut self, url: Url, redirects: bool) -> anyhow::Result<Response> {
        let mut response = self.request(Method::GET, &url, true).await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.authenticate(response.headers()).await?;
            firemage_trace_context::note_resends(1);
            response = self.request(Method::GET, &url, true).await?;
        }
        let mut current = url;
        for _ in 0..5 {
            if !response.status().is_redirection() {
                break;
            }
            if !(redirects) {
                return Err(firemage_errors::upstream!(
                    "registry manifest and authentication redirects are not allowed"
                ));
            };
            let location = response
                .headers()
                .get(header::LOCATION)
                .expected(
                    firemage_errors::Kind::Upstream,
                    "registry redirect has no location",
                )?
                .to_str()
                .expected(firemage_errors::Kind::Upstream, "invalid registry redirect")?;
            let next = current
                .join(location)
                .map_err(|_| firemage_errors::upstream!("invalid registry redirect"))?;
            let next = https_url(next.as_str())?;
            self.options.ensure_destination(&next)?;
            // Signed CDN URLs are supported; credentials stay on the registry origin.
            response = self
                .request(Method::GET, &next, next.origin() == self.origin.origin())
                .await?;
            current = next;
        }
        if !(response.status().is_success()) {
            return Err(firemage_errors::upstream!(
                "OCI registry request failed with HTTP {}",
                response.status().as_u16()
            ));
        };
        Ok(response)
    }

    /// One request with the manifest `Accept` list, so HEAD and GET negotiate the same digest.
    pub(super) async fn request(
        &self,
        method: Method,
        url: &Url,
        authenticated: bool,
    ) -> anyhow::Result<Response> {
        let mut request = self
            .client
            .request(method, url.clone())
            .header(header::ACCEPT, super::manifest::ACCEPT);
        if authenticated && let Some(value) = &self.authorization {
            request = request.header(header::AUTHORIZATION, value.clone());
        }
        // The host only: a registry path names a repository, which may be private.
        if let Some(host) = url.host_str() {
            firemage_trace_context::note_peer(host, None);
        }
        let response = self
            .options
            .execute(&self.client, request.build()?)
            .await
            .map_err(|_| firemage_errors::upstream!("OCI registry connection failed"))?;
        firemage_trace_context::note_status(response.status().as_u16());
        Ok(response)
    }
}
