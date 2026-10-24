use crate::{ClientPolicy, transport::Target};
use firemage_request_signing::SecretResolver;

/// Connects to approved addresses while keeping the original HTTP host and TLS identity.
pub async fn send_pinned(
    url: &url::Url,
    method: reqwest::Method,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
) -> anyhow::Result<reqwest::Response> {
    anyhow::ensure!(
        !policy.timeout.is_zero() && policy.timeout <= std::time::Duration::from_secs(3600),
        "invalid outbound timeout"
    );
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("outbound URL requires host"))?
        .trim_matches(['[', ']']);
    let addresses = policy
        .resolved
        .get(host)
        .ok_or_else(|| anyhow::anyhow!("outbound destination was not pinned"))?;
    let targets: Vec<_> = addresses.iter().copied().map(Target::Address).collect();
    let mut request = reqwest::Request::new(method, url.clone());
    *request.headers_mut() = headers;
    *request.body_mut() = Some(body.into());
    crate::send_streaming(
        request,
        &targets,
        policy,
        secrets,
        None,
        tokio::time::Instant::now() + policy.timeout,
    )
    .await
}
