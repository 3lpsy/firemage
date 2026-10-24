use crate::{
    ClientPolicy,
    transport::{Target, connect, tls},
};
use firemage_request_signing::SecretResolver;
use http_body_util::BodyExt;
use hyper_util::rt::TokioIo;

/// Sends one bounded API request through an explicit target with separate destination TLS trust.
/// The deadline covers connect, TLS, headers and the complete response body. Redirects are returned.
pub async fn send_target(
    request: reqwest::Request,
    target: &Target,
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
    destination_ca: Option<&str>,
    max_response: usize,
) -> anyhow::Result<reqwest::Response> {
    anyhow::ensure!(
        !policy.timeout.is_zero() && policy.timeout <= std::time::Duration::from_secs(3600),
        "invalid outbound timeout"
    );
    anyhow::ensure!(
        max_response > 0 && max_response <= 1024 * 1024,
        "invalid response limit"
    );
    tokio::time::timeout(
        policy.timeout,
        send(
            request,
            target,
            policy,
            secrets,
            destination_ca,
            max_response,
        ),
    )
    .await
    .map_err(|_| anyhow::anyhow!("outbound request timed out"))?
    .map_err(|_| anyhow::anyhow!("outbound request failed"))
}

async fn send(
    request: reqwest::Request,
    target: &Target,
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
    destination_ca: Option<&str>,
    max_response: usize,
) -> anyhow::Result<reqwest::Response> {
    let url = request.url();
    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "invalid outbound URL"
    );
    anyhow::ensure!(
        !policy.require_proxy || policy.proxy.is_some(),
        "an upstream proxy is required"
    );
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("outbound host missing"))?
        .trim_matches(['[', ']']);
    let port = url
        .port_or_known_default()
        .ok_or_else(|| anyhow::anyhow!("outbound port missing"))?;
    match target {
        Target::Name(name, selected_port) => anyhow::ensure!(
            policy.proxy.is_some() && name == host && *selected_port == port,
            "outbound target does not match URL"
        ),
        Target::Address(address) => {
            anyhow::ensure!(address.port() == port, "outbound port mismatch")
        }
    }
    let body = match request.body() {
        None => &[][..],
        Some(body) => body
            .as_bytes()
            .ok_or_else(|| anyhow::anyhow!("streaming API bodies unsupported"))?,
    };
    anyhow::ensure!(body.len() <= 1024 * 1024, "outbound request body too large");
    if let Some(proxy) = &policy.proxy {
        proxy.validate()?;
    }
    let stream = connect(target, policy.proxy.as_ref(), secrets).await?;
    let stream = if url.scheme() == "https" {
        tls(stream, host, destination_ca).await?
    } else {
        stream
    };
    let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
        .max_headers(64)
        .max_buf_size(32768)
        .handshake(TokioIo::new(stream))
        .await?;
    let connection = tokio::spawn(async move {
        let _ = connection.await;
    });
    // Aborting the driver on cancellation also closes its socket.
    struct Driver(tokio::task::JoinHandle<()>);
    impl Drop for Driver {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _driver = Driver(connection);
    let mut outgoing = hyper::Request::builder()
        .method(request.method().clone())
        .uri(&url[url::Position::BeforePath..])
        .body(http_body_util::Full::new(bytes::Bytes::copy_from_slice(
            body,
        )))?;
    *outgoing.headers_mut() = request.headers().clone();
    outgoing.headers_mut().insert(
        reqwest::header::HOST,
        reqwest::header::HeaderValue::from_str(
            &url[url::Position::BeforeHost..url::Position::AfterPort],
        )?,
    );
    outgoing
        .headers_mut()
        .remove(reqwest::header::PROXY_AUTHORIZATION);
    outgoing
        .headers_mut()
        .remove(reqwest::header::TRANSFER_ENCODING);
    outgoing
        .headers_mut()
        .insert(reqwest::header::CONTENT_LENGTH, body.len().into());
    let response = sender.send_request(outgoing).await?;
    let (parts, mut incoming) = response.into_parts();
    let mut bytes = Vec::new();
    while let Some(frame) = incoming.frame().await {
        if let Ok(data) = frame?.into_data() {
            anyhow::ensure!(
                data.len() <= max_response.saturating_sub(bytes.len()),
                "outbound response too large"
            );
            bytes.extend_from_slice(&data);
        }
    }
    Ok(reqwest::Response::from(hyper::Response::from_parts(
        parts,
        reqwest::Body::from(bytes),
    )))
}
