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
    for hop in 0..=MAX_REDIRECTS {
        options.ensure_destination(&url)?;
        // The host only: a release or presigned path can name an object key.
        if let Some(host) = url.host_str() {
            firemage_trace_context::note_peer(host, None);
        }
        let response = options
            .execute(client, client.get(url.clone()).build()?)
            .await?;
        firemage_trace_context::note_status(response.status().as_u16());
        firemage_trace_context::note_resends(hop as u32);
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
        if !(location.len() <= 4096) {
            return Err(firemage_errors::upstream!(
                "remote asset redirect URL is too long"
            ));
        };
        url = url.join(location)?;
        if !(url.scheme() == "https" && url.username().is_empty() && url.password().is_none()) {
            return Err(firemage_errors::upstream!(
                "remote asset redirect must stay on HTTPS without credentials"
            ));
        };
    }
    Err(firemage_errors::upstream!(
        "remote asset exceeded {MAX_REDIRECTS} redirects"
    ))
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
