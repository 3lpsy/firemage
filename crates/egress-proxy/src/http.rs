use crate::{
    authority,
    ca::Authority,
    denied::Denied,
    forwarding, redact,
    sink::{EgressSink, ProxyEvent, ProxyKind},
    timeout::UpstreamTimeout,
};
use bytes::Bytes;
use firemage_egress_policy::HttpProxy;
use firemage_request_signing::SecretResolver;
use firemage_wire::Verdict;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_util::sync::CancellationToken;

pub(crate) type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(crate) type Body = http_body_util::combinators::BoxBody<Bytes, BoxError>;

pub(crate) fn response(status: StatusCode, body: impl Into<Bytes>) -> Response<Body> {
    let mut response = Response::new(
        Full::new(body.into())
            .map_err(|never| match never {})
            .boxed(),
    );
    *response.status_mut() = status;
    response
}

pub(crate) struct Context {
    pub _permit: tokio::sync::OwnedSemaphorePermit,
    pub policy: Arc<HttpProxy>,
    pub ca: Arc<Authority>,
    pub cancel: CancellationToken,
    pub tasks: tokio_util::task::TaskTracker,
    pub secrets: Arc<dyn SecretResolver>,
    pub upstream: Option<firemage_egress_policy::UpstreamProxy>,
    pub vm: String,
    pub sink: Arc<dyn EgressSink>,
}

pub(crate) async fn serve(stream: TcpStream, context: Arc<Context>) {
    let cancel = context.cancel.clone();
    let service = service_fn(move |request| handle(request, context.clone()));
    tokio::select! {
        _ = cancel.cancelled() => {},
        _ = http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(std::time::Duration::from_secs(10)).max_buf_size(32768).serve_connection(TokioIo::new(stream),service).with_upgrades() => {}
    }
}

async fn handle(
    mut request: Request<Incoming>,
    context: Arc<Context>,
) -> Result<Response<Body>, Infallible> {
    if request.method() != "CONNECT" {
        return Ok(forward_or_deny(request, context, None).await);
    }
    let checked = (|| -> anyhow::Result<_> {
        anyhow::ensure!(
            request.uri().scheme().is_none() && request.uri().path_and_query().is_none(),
            "invalid CONNECT target"
        );
        let value = request
            .uri()
            .authority()
            .ok_or_else(|| anyhow::anyhow!("CONNECT authority required"))?;
        anyhow::ensure!(value.port_u16().is_some(), "CONNECT requires explicit port");
        let target = authority::parse(value.as_str(), 443)?;
        authority::ensure_host(&request, &target, 443)?;
        anyhow::ensure!(
            !request.headers().contains_key("transfer-encoding")
                && request
                    .headers()
                    .get("content-length")
                    .is_none_or(|v| v == "0"),
            "CONNECT body denied"
        );
        anyhow::ensure!(
            context.policy.is_connect_allowed(&target.0, target.1),
            "CONNECT destination denied"
        );
        let acceptor = context.ca.acceptor(&target.0)?;
        Ok((target, acceptor))
    })();
    let (target, acceptor) = match checked {
        Ok(checked) => checked,
        Err(error) => {
            let mut event = ProxyEvent::new(&context.vm, ProxyKind::Connect, Verdict::Denied);
            event.reason = Some(crate::manager::short_reason(&error));
            event.host = request.uri().host().map(str::to_owned);
            event.port = request.uri().port_u16();
            event.method = Some("CONNECT".into());
            context.sink.emit(event);
            return Ok(response(StatusCode::FORBIDDEN, "CONNECT denied\n"));
        }
    };
    let upgrade = hyper::upgrade::on(&mut request);
    context.tasks.clone().spawn(async move {
        let cancel = context.cancel.clone();
        let work = async {
            let stream = TokioIo::new(upgrade.await?);
            let tls =
                tokio::time::timeout(std::time::Duration::from_secs(15), acceptor.accept(stream))
                    .await??;
            if tls
                .get_ref()
                .1
                .server_name()
                .is_some_and(|name| !name.eq_ignore_ascii_case(&target.0))
            {
                anyhow::bail!("TLS SNI mismatch");
            }
            serve_intercepted(tls, context, target).await;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! { _ = cancel.cancelled() => {}, _ = work => {} }
    });
    Ok(response(StatusCode::OK, Bytes::new()))
}

async fn serve_intercepted<I: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: I,
    context: Arc<Context>,
    target: (String, u16),
) {
    let service = service_fn(move |request| {
        let context = context.clone();
        let target = target.clone();
        async move { Ok::<_, Infallible>(forward_or_deny(request, context, Some(target)).await) }
    });
    let _ = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(std::time::Duration::from_secs(10))
        .max_buf_size(32768)
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

/// Denials answer 403, an upstream timeout 504, other upstream failures 403; the event tells them apart.
async fn forward_or_deny(
    request: Request<Incoming>,
    context: Arc<Context>,
    target: Option<(String, u16)>,
) -> Response<Body> {
    let started = std::time::Instant::now();
    let mut event = ProxyEvent::new(&context.vm, ProxyKind::Http, Verdict::Allowed);
    event.method = Some(request.method().as_str().to_owned());
    event.scheme = Some(if target.is_some() { "https" } else { "http" }.into());
    event.host = target
        .as_ref()
        .map(|t| t.0.clone())
        .or_else(|| request.uri().host().map(str::to_owned));
    event.port = target
        .as_ref()
        .map(|t| t.1)
        .or_else(|| request.uri().port_u16());
    event.path = request
        .uri()
        .path_and_query()
        .map(|p| redact::path_with_query_names(p.as_str()));
    let sink = context.sink.clone();
    match forwarding::forward(request, context, target, &mut event).await {
        Ok(response) => {
            event.status = Some(response.status().as_u16());
            let (parts, body) = response.into_parts();
            let mut detail = serde_json::Map::new();
            for name in ["content-type", "content-length"] {
                if let Some(value) = parts.headers.get(name).and_then(|v| v.to_str().ok()) {
                    detail.insert(name.into(), value.into());
                }
            }
            event.detail = Some(serde_json::Value::Object(detail));
            let body = crate::counting::CountedBody::new(body, move |bytes| {
                event.bytes_in = bytes;
                event.duration_ms = started.elapsed().as_millis() as u64;
                sink.emit(event);
            });
            Response::from_parts(parts, BodyExt::boxed(body))
        }
        Err(error) => {
            event.verdict = if error.is::<Denied>() {
                Verdict::Denied
            } else {
                Verdict::Failed
            };
            event.reason = Some(crate::manager::short_reason(&error));
            event.duration_ms = started.elapsed().as_millis() as u64;
            sink.emit(event);
            if error.is::<UpstreamTimeout>() {
                response(StatusCode::GATEWAY_TIMEOUT, "Upstream response timed out\n")
            } else {
                response(
                    StatusCode::FORBIDDEN,
                    "Request denied or upstream unavailable\n",
                )
            }
        }
    }
}
