use anyhow::Context;
use reqwest::{Client, Response, Url, header::LOCATION};

const MAX_REDIRECTS: usize = 5;

/// GETs `url`, following up to five redirects that stay on HTTPS without credentials, so
/// release assets and presigned URLs resolve. Every hop reuses the caller's client policy
/// and passes the registry options' public-destination check.
pub(crate) async fn get_following_redirects(
    client: &Client,
    url: Url,
    options: &crate::RegistryOptions,
) -> anyhow::Result<Response> {
    let mut url = url;
    for _ in 0..=MAX_REDIRECTS {
        options.ensure_destination(&url)?;
        let response = options
            .execute(client, client.get(url.clone()).build()?)
            .await?;
        if !response.status().is_redirection() {
            return response
                .error_for_status()
                .map_err(|error| fetch_error(&url, error));
        }
        let location = response
            .headers()
            .get(LOCATION)
            .context("remote asset redirect has no Location")?
            .to_str()
            .context("remote asset redirect Location is not ASCII")?;
        anyhow::ensure!(
            location.len() <= 4096,
            "remote asset redirect URL is too long"
        );
        url = url.join(location)?;
        anyhow::ensure!(
            url.scheme() == "https" && url.username().is_empty() && url.password().is_none(),
            "remote asset redirect must stay on HTTPS without credentials"
        );
    }
    anyhow::bail!("remote asset exceeded {MAX_REDIRECTS} redirects")
}

/// reqwest's Display appends the full URL, presigned query included; this keeps the status
/// in the outer message (the one users see) and only a redacted URL.
fn fetch_error(url: &Url, error: reqwest::Error) -> anyhow::Error {
    let outcome = match error.status() {
        Some(status) => format!("returned HTTP {status}"),
        None => "request failed".to_owned(),
    };
    let url = firemage_redact::redact_url(url);
    anyhow::Error::new(error.without_url()).context(format!("remote asset {url} {outcome}"))
}
