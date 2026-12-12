use super::{
    body::{ObservedBody, RequestBody},
    headers,
};
use crate::*;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::{Request, Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use std::{
    convert::Infallible,
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
type Reply = Response<BoxBody<Bytes, io::Error>>;
struct Context {
    config: Arc<ProxyConfig>,
    peer: SocketAddr,
    sni: Option<String>,
    _admission: Arc<crate::server::Admission>,
}
pub(crate) async fn serve(
    stream: BoxStream,
    peer: SocketAddr,
    sni: Option<String>,
    h2: bool,
    config: Arc<ProxyConfig>,
    admission: Arc<crate::server::Admission>,
) -> io::Result<()> {
    let context = Arc::new(Context {
        config: config.clone(),
        peer,
        sni,
        _admission: admission,
    });
    let service = service_fn(move |request| {
        let context = context.clone();
        async move {
            Ok::<_, Infallible>(
                forward(request, context)
                    .await
                    .unwrap_or_else(|_| error(hyper::StatusCode::BAD_GATEWAY)),
            )
        }
    });
    let mut builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
    builder
        .http1()
        .max_buf_size(config.definition.limits.max_header_bytes as usize)
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(
            config.definition.limits.handshake_timeout_secs.into(),
        ));
    builder
        .http2()
        .max_concurrent_streams(config.definition.limits.max_connections_per_client)
        .max_header_list_size(config.definition.limits.max_header_bytes);
    let builder = if h2 {
        builder.http2_only()
    } else {
        builder.http1_only()
    };
    tokio::select! {_=config.cancel.cancelled()=>Ok(()),result=builder.serve_connection_with_upgrades(TokioIo::new(stream),service)=>result.map_err(|_|io::Error::other("service HTTP connection failed"))}
}
async fn forward(mut request: Request<Incoming>, context: Arc<Context>) -> io::Result<Reply> {
    let config = &context.config;
    if request.method().as_str().len() > 32 {
        return Ok(error(hyper::StatusCode::BAD_REQUEST));
    }
    if request.method() == hyper::Method::CONNECT {
        return Ok(error(hyper::StatusCode::METHOD_NOT_ALLOWED));
    }
    let secure = config.definition.listener.tls().is_some();
    let (hostname, authority) = match headers::authority(&request, secure) {
        Ok(v) => v,
        Err(_) => return Ok(error(hyper::StatusCode::BAD_REQUEST)),
    };
    if secure && context.sni.as_deref() != Some(&hostname) {
        return Ok(error(hyper::StatusCode::MISDIRECTED_REQUEST));
    }
    let Some(route) = config.definition.route_for_hostname(&hostname).cloned() else {
        return Ok(error(hyper::StatusCode::NOT_FOUND));
    };
    let upgrade = if firemage_http_upgrade::is_attempt(request.headers()) {
        match firemage_http_upgrade::Handshake::request(&request, &[]) {
            Ok(v) => Some(v),
            Err(_) => return Ok(error(hyper::StatusCode::BAD_REQUEST)),
        }
    } else {
        None
    };
    if upgrade.is_some() && !route.websocket {
        return Ok(error(hyper::StatusCode::FORBIDDEN));
    }
    let client_upgrade = upgrade.as_ref().map(|_| hyper::upgrade::on(&mut request));
    let method = request.method().to_string();
    let path = request.uri().path().chars().take(2048).collect();
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|v| v.as_str())
        .unwrap_or("/");
    *request.uri_mut() = path_and_query.parse().map_err(io::Error::other)?;
    *request.version_mut() = hyper::Version::HTTP_11;
    if headers::clean(request.headers_mut(), upgrade.is_some()).is_err() {
        return Ok(error(hyper::StatusCode::BAD_REQUEST));
    }
    headers::forwarded(request.headers_mut(), context.peer, secure, &authority)?;
    request
        .headers_mut()
        .insert("host", authority.parse().map_err(io::Error::other)?);
    let id = crate::server::NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let lease = Lease {
        connector: config.connector.clone(),
        id,
    };
    let guest = match crate::server::backend(config, &route, id).await {
        Ok(v) => v,
        Err(_) => return Ok(error(hyper::StatusCode::SERVICE_UNAVAILABLE)),
    };
    let start = Instant::now();
    let incoming = Arc::new(AtomicU64::new(0));
    let (uploaded, mut upload_done) = tokio::sync::oneshot::channel();
    let uploaded = if hyper::body::Body::is_end_stream(request.body()) {
        let _ = uploaded.send(());
        None
    } else {
        Some(uploaded)
    };
    let idle = Duration::from_secs(config.definition.limits.idle_timeout_secs.into());
    let request = request.map(|inner| RequestBody {
        idle,
        deadline: Box::pin(tokio::time::sleep(idle)),
        inner,
        incoming: incoming.clone(),
        done: uploaded,
    });
    let mut builder = hyper::client::conn::http1::Builder::new();
    builder.max_buf_size(config.definition.limits.max_header_bytes as usize);
    let (mut sender, connection) = builder
        .handshake(TokioIo::new(guest))
        .await
        .map_err(|_| io::Error::other("guest HTTP handshake failed"))?;
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    let parent_cancel = config.cancel.clone();
    tokio::spawn(async move {
        tokio::select! {_=task_cancel.cancelled()=>{},_=parent_cancel.cancelled()=>{},_=connection.with_upgrades()=>{}}
    });
    let mut guard = CancelGuard(Some(cancel.clone()));
    let response = sender.send_request(request);
    tokio::pin!(response);
    let mut response=tokio::select! {
        _=config.cancel.cancelled()=>return Err(io::Error::other("service cancelled")),
        result=&mut response=>result,
        _=&mut upload_done=>tokio::time::timeout(Duration::from_secs(config.definition.limits.handshake_timeout_secs.into()),&mut response).await.map_err(|_|io::Error::other("guest HTTP response timeout"))?,
    }.map_err(|_|io::Error::other("guest HTTP response failed"))?;
    if response.status() == 101 {
        let (Some(expected), Some(client_upgrade)) = (upgrade, client_upgrade) else {
            return Ok(error(hyper::StatusCode::BAD_GATEWAY));
        };
        if expected.response(&response).is_err() {
            return Ok(error(hyper::StatusCode::BAD_GATEWAY));
        }
        let guest_upgrade = hyper::upgrade::on(&mut response);
        headers::clean(response.headers_mut(), true)?;
        let mut event = crate::relay::event(id, &route.id, ServiceProtocol::Websocket);
        event.client_address = config.record_client_addresses.then_some(context.peer);
        event.hostname = Some(hostname.clone());
        event.http = Some(ServiceHttpObservation {
            method,
            hostname,
            path,
            status: 101,
        });
        let config = config.clone();
        tokio::spawn(async move {
            let _keep = (lease, guard, context);
            let streams = tokio::time::timeout(
                Duration::from_secs(config.definition.limits.handshake_timeout_secs.into()),
                async { Ok::<_, hyper::Error>((client_upgrade.await?, guest_upgrade.await?)) },
            )
            .await;
            if let Ok(Ok((client, guest))) = streams {
                crate::relay::relay(
                    Box::new(TokioIo::new(client)),
                    Box::new(TokioIo::new(guest)),
                    config,
                    event,
                )
                .await;
            }
        });
        return Ok(response.map(|_| empty()));
    }
    headers::clean(response.headers_mut(), false)?;
    let mut event = crate::relay::event(id, &route.id, ServiceProtocol::Http);
    event.client_address = config.record_client_addresses.then_some(context.peer);
    event.hostname = Some(hostname.clone());
    event.http = Some(ServiceHttpObservation {
        method,
        hostname,
        path,
        status: response.status().as_u16(),
    });
    config.sink.observe(event.clone());
    guard.0.take();
    Ok(response.map(|inner| {
        ObservedBody {
            idle,
            deadline: Box::pin(tokio::time::sleep(idle)),
            inner,
            event,
            incoming,
            sink: config.sink.clone(),
            lease: Some(lease),
            cancel,
            start,
        }
        .boxed()
    }))
}
struct CancelGuard(Option<CancellationToken>);
impl Drop for CancelGuard {
    fn drop(&mut self) {
        if let Some(cancel) = &self.0 {
            cancel.cancel();
        }
    }
}
fn empty() -> BoxBody<Bytes, io::Error> {
    Full::new(Bytes::new())
        .map_err(|never| match never {})
        .boxed()
}
fn error(status: hyper::StatusCode) -> Reply {
    let mut response = Response::new(empty());
    *response.status_mut() = status;
    response
}
