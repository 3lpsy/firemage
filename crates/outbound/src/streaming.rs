use crate::{
    ClientPolicy, OutboundFailure,
    transport::{Target, connect, tls},
};
use firemage_request_signing::SecretResolver;
use http_body_util::BodyExt;
use hyper_util::rt::TokioIo;
use reqwest::ResponseBuilderExt;
use tokio::time::Instant;

/// One deadline covers address retries, TLS, HTTP headers and streaming body consumption.
/// The caller validates the targets and reuses the deadline across redirects and token requests.
pub async fn send_streaming(
    request: reqwest::Request,
    targets: &[Target],
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
    destination_ca: Option<&str>,
    deadline: Instant,
) -> anyhow::Result<reqwest::Response> {
    tokio::time::timeout_at(
        deadline,
        send(request, targets, policy, secrets, destination_ca, deadline),
    )
    .await
    .map_err(|_| crate::Unavailable)?
}

async fn send(
    mut request: reqwest::Request,
    targets: &[Target],
    policy: &ClientPolicy,
    secrets: &dyn SecretResolver,
    destination_ca: Option<&str>,
    deadline: Instant,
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
    anyhow::ensure!(
        !targets.is_empty() && targets.len() <= 64,
        "invalid outbound target count"
    );
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("outbound host missing"))?
        .trim_matches(['[', ']']);
    let port = url
        .port_or_known_default()
        .ok_or_else(|| anyhow::anyhow!("outbound port missing"))?;
    for target in targets {
        match target {
            Target::Address(address) => {
                anyhow::ensure!(address.port() == port, "outbound port mismatch")
            }
            Target::Name(name, selected_port) => anyhow::ensure!(
                policy.proxy.is_some() && name == host && *selected_port == port,
                "outbound target does not match URL"
            ),
        }
    }
    if let Some(proxy) = &policy.proxy {
        proxy.validate()?;
    }
    let mut connected = None;
    for target in targets {
        match connect(target, policy.proxy.as_ref(), secrets).await {
            Ok(stream) => {
                connected = Some(stream);
                break;
            }
            Err(error) if crate::unavailable::is_unavailable(&error) => {}
            // A proxy's CONNECT status is a number Firemage parsed; other refusals stay one class.
            Err(error) => {
                return Err(match error.downcast_ref::<OutboundFailure>() {
                    Some(failure @ OutboundFailure::ProxyStatus(_)) => (*failure).into(),
                    _ => OutboundFailure::ProxyRefused.into(),
                });
            }
        }
    }
    let stream = connected.ok_or(crate::Unavailable)?;
    let stream = if url.scheme() == "https" {
        tls(stream, host, destination_ca)
            .await
            .map_err(|_| OutboundFailure::DestinationTls)?
    } else {
        stream
    };
    let authority = reqwest::header::HeaderValue::from_str(
        &url[url::Position::BeforeHost..url::Position::AfterPort],
    )?;
    let path = url[url::Position::BeforePath..].to_owned();
    let response_url = url.clone();
    let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
        .max_headers(128)
        .max_buf_size(65536)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|_| OutboundFailure::HttpSetup)?;
    let driver = Driver(tokio::spawn(async move {
        let _ = connection.await;
    }));
    let body = request
        .body_mut()
        .take()
        .unwrap_or_else(|| reqwest::Body::from(Vec::new()));
    let mut outgoing = hyper::Request::builder()
        .method(request.method().clone())
        .uri(path)
        .body(body)?;
    *outgoing.headers_mut() = request.headers().clone();
    outgoing
        .headers_mut()
        .insert(reqwest::header::HOST, authority);
    outgoing
        .headers_mut()
        .remove(reqwest::header::PROXY_AUTHORIZATION);
    let response = sender
        .send_request(outgoing)
        .await
        .map_err(|_| OutboundFailure::HttpRequest)?;
    let (parts, body) = response.into_parts();
    let stream = futures_util::stream::unfold(
        Some((body.into_data_stream(), driver)),
        move |state| async move {
            use futures_util::StreamExt;
            let (mut body, driver) = state?;
            match tokio::time::timeout_at(deadline, body.next()).await {
                Ok(Some(Ok(bytes))) => Some((Ok(bytes), Some((body, driver)))),
                Ok(None) => None,
                Ok(Some(Err(_))) => {
                    Some((Err(std::io::Error::other("outbound body failed")), None))
                }
                Err(_) => Some((
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "outbound deadline expired",
                    )),
                    None,
                )),
            }
        },
    );
    let mut response = hyper::Response::builder()
        .status(parts.status)
        .version(parts.version)
        .url(response_url)
        .body(reqwest::Body::wrap_stream(stream))?;
    *response.headers_mut() = parts.headers;
    Ok(reqwest::Response::from(response))
}

// A dropped response or cancelled request also closes its connection task.
struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}
