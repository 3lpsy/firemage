use crate::hop::note_hop;
use crate::{Directory, Staged, stage::Stage};
use firemage_outbound::{ClientPolicy, PublicResolver};
use firemage_trace_context::{Operation, Unit, note_status};

/// The closing line of a failed download: its error can name a URL that carries a token.
const DOWNLOAD_FAILED: &str = "download failed";

impl Directory {
    /// Direct download that may reach public destinations only.
    pub async fn download(&self, url: &str, sha256: Option<&str>) -> anyhow::Result<Staged> {
        self.download_with_policy(
            url,
            sha256,
            &Default::default(),
            &PublicResolver::default(),
            &firemage_outbound::NoSecrets,
        )
        .await
    }
    /// `destinations` vets the URL and every redirect hop, and each hop pins the vetted addresses.
    pub async fn download_with_policy(
        &self,
        url: &str,
        sha256: Option<&str>,
        policy: &ClientPolicy,
        destinations: &PublicResolver,
        secrets: &dyn firemage_request_signing::SecretResolver,
    ) -> anyhow::Result<Staged> {
        if let Some(hash) = sha256 {
            firemage_errors::ensure_valid!(
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid SHA-256 digest"
            );
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(300),
            Unit::new(Operation::HttpDownload).run_reported(
                fetch_inner(self, url, sha256, policy, destinations, secrets),
                |_| DOWNLOAD_FAILED,
            ),
        )
        .await
        .map_err(|_| firemage_errors::upstream!("catalog download exceeded 300 seconds"))?
    }
}

async fn fetch_inner(
    catalog: &Directory,
    source: &str,
    sha256: Option<&str>,
    policy: &ClientPolicy,
    destinations: &PublicResolver,
    secrets: &dyn firemage_request_signing::SecretResolver,
) -> anyhow::Result<Staged> {
    firemage_errors::ensure_valid!(source.len() <= 4096, "catalog URL is too long");
    let mut url = reqwest::Url::parse(source)?;
    ensure_url(&url, destinations)?;
    let mut redirects = 0;
    let response = loop {
        let routing = pinned_policy(&url, policy, destinations).await?;
        note_hop(&url, redirects);
        let response = firemage_outbound::send_pinned(
            &url,
            reqwest::Method::GET,
            Default::default(),
            vec![],
            &routing,
            secrets,
        )
        .await?;
        note_status(response.status().as_u16());
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .ok_or_else(|| firemage_errors::upstream!("catalog redirect is missing Location"))?
                .to_str()?;
            url = redirect_target(&url, location, redirects, destinations)?;
            redirects += 1;
            continue;
        }
        if !(response.status().is_success()) {
            return Err(firemage_errors::upstream!(
                "catalog download failed with HTTP {}",
                response.status()
            ));
        };
        break response;
    };
    save_response(catalog, response, sha256).await
}

pub(crate) async fn save_response(
    catalog: &Directory,
    mut response: reqwest::Response,
    sha256: Option<&str>,
) -> anyhow::Result<Staged> {
    let maximum = catalog.maximum();
    firemage_errors::ensure_valid!(
        response.content_length().is_none_or(|size| size <= maximum),
        "download exceeds {maximum} bytes"
    );
    let mut stage = Stage::new(catalog)?;
    while let Some(chunk) = response.chunk().await? {
        stage.write(&chunk).await?;
    }
    stage.finish(sha256).await
}
// Recheck each redirect before resolving it, including HTTPS downgrade and literal IP targets.
pub(crate) fn redirect_target(
    base: &reqwest::Url,
    location: &str,
    followed: usize,
    destinations: &PublicResolver,
) -> anyhow::Result<reqwest::Url> {
    if !(followed < 5) {
        return Err(firemage_errors::upstream!(
            "catalog download exceeded five redirects"
        ));
    };
    if !(location.len() <= 4096) {
        return Err(firemage_errors::upstream!(
            "catalog redirect URL is too long"
        ));
    };
    let target = base.join(location)?;
    ensure_url(&target, destinations)?;
    Ok(target)
}
fn ensure_url(url: &reqwest::Url, destinations: &PublicResolver) -> anyhow::Result<()> {
    validate_url(url)?;
    destinations.ensure_url(url)
}
fn validate_url(url: &reqwest::Url) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(url.as_str().len() <= 4096, "catalog URL is too long");
    firemage_errors::ensure_valid!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "catalog URL must use HTTPS without credentials or fragment"
    );
    firemage_errors::ensure_valid!(url.host_str().is_some(), "catalog URL requires a host");
    Ok(())
}
// Resolves the hop once and pins its vetted addresses so the connection cannot be rebound.
pub(crate) async fn pinned_policy(
    url: &reqwest::Url,
    policy: &ClientPolicy,
    destinations: &PublicResolver,
) -> anyhow::Result<ClientPolicy> {
    ensure_url(url, destinations)?;
    let host = url.host_str().unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or(443);
    let addresses = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        destinations.addresses(host, port),
    )
    .await??;
    let mut policy = policy.clone();
    policy.timeout = std::time::Duration::from_secs(300);
    policy
        .resolved
        .insert(host.trim_matches(['[', ']']).to_owned(), addresses);
    Ok(policy)
}

impl Directory {
    /// Explicit resource routing revalidates each redirect and keeps one authorization deadline.
    pub async fn download_routed(
        &self,
        source: &str,
        sha256: Option<&str>,
        client: &firemage_outbound::RoutedClient,
    ) -> anyhow::Result<Staged> {
        self.download_authenticated(source, sha256, client, None)
            .await
    }

    pub async fn download_authenticated(
        &self,
        source: &str,
        sha256: Option<&str>,
        client: &firemage_outbound::RoutedClient,
        auth: Option<&firemage_asset_http::AssetRequestAuth>,
    ) -> anyhow::Result<Staged> {
        if let Some(hash) = sha256 {
            firemage_errors::ensure_valid!(
                hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "invalid SHA-256 digest"
            );
        }
        let url = reqwest::Url::parse(source)?;
        validate_url(&url)?;
        Unit::new(Operation::HttpDownload)
            .run_reported(self.fetch_routed(url, sha256, client, auth), |_| {
                DOWNLOAD_FAILED
            })
            .await
    }

    async fn fetch_routed(
        &self,
        mut url: reqwest::Url,
        sha256: Option<&str>,
        client: &firemage_outbound::RoutedClient,
        auth: Option<&firemage_asset_http::AssetRequestAuth>,
    ) -> anyhow::Result<Staged> {
        for followed in 0..=5 {
            let mut request = reqwest::Request::new(reqwest::Method::GET, url.clone());
            if let Some(auth) = auth {
                auth.apply(&mut request, &[]).await?;
            }
            note_hop(&url, followed);
            let response = client.execute(request).await?;
            note_status(response.status().as_u16());
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .ok_or_else(|| {
                        firemage_errors::upstream!("catalog redirect is missing Location")
                    })?
                    .to_str()?;
                if !(followed < 5 && location.len() <= 4096) {
                    return Err(firemage_errors::upstream!(
                        "catalog redirect limit exceeded"
                    ));
                };
                url = url.join(location)?;
                validate_url(&url)?;
                continue;
            }
            if !(response.status().is_success()) {
                return Err(firemage_errors::upstream!(
                    "catalog download failed with HTTP {}",
                    response.status()
                ));
            };
            return save_response(self, response, sha256).await;
        }
        Err(firemage_errors::upstream!(
            "catalog download exceeded five redirects"
        ))
    }
}
