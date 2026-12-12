use super::{body, exchange, headers::clean_headers};
use crate::{
    client::Intercepted,
    denied::ensure_allowed,
    http::{Body, Context},
    redact, resolve,
    sink::ProxyEvent,
    transport,
};
use anyhow::Result;
use firemage_egress_policy::HttpScheme;
use http_body_util::{BodyExt, Full};
use hyper::{Request, Response, body::Incoming};
use hyper_util::rt::TokioIo;
use std::sync::Arc;

/// `event` collects the matched rule, request size and redacted headers for the sink.
pub(crate) async fn forward(
    mut request: Request<Incoming>,
    context: Arc<Context>,
    intercepted: Option<Intercepted>,
    event: &mut ProxyEvent,
) -> Result<Response<Body>> {
    let is_head = request.method() == hyper::Method::HEAD;
    let websocket_attempt = crate::websocket::is_attempt(request.headers());
    let route = super::routing::select(&request, &context, intercepted, event)?;
    let rule = &context.policy.rules[route.index];
    // DNS, address pinning, TLS and `Host` all use the rule's real host behind a virtual one.
    let (scheme, authority) = (
        route.scheme,
        (rule.upstream_host(&route.authority.0), route.authority.1),
    );
    event.rule = Some(redact::rule_label(rule, route.index));
    ensure_allowed!(
        rule.is_credential_scheme(scheme),
        "credentials are injected only over HTTPS"
    );
    ensure_allowed!(
        !websocket_attempt || rule.websocket.is_some(),
        "WebSocket disabled by matched rule"
    );
    let mut written = firemage_request_signing::written_headers(rule.signing.as_ref());
    written.extend(
        rule.headers
            .keys()
            .filter_map(|name| name.parse::<hyper::header::HeaderName>().ok()),
    );
    let handshake = if websocket_attempt {
        Some(
            crate::websocket::Handshake::request(&request, &written)
                .map_err(|_| crate::denied::Denied("invalid WebSocket handshake"))?,
        )
    } else {
        None
    };
    let guest_upgrade = handshake.as_ref().map(|_| hyper::upgrade::on(&mut request));
    let deadline = tokio::time::Instant::now() + rule.upstream_timeout();
    // One client span per relayed request, to the upstream's response headers. The guest's
    // headers pass untouched: no trace of ours is injected toward a third party.
    let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::EgressRequest)
        .with_vm(&context.vm);
    // An upstream error can name the guest's request URL.
    let work = unit.run_reported(async {
        firemage_trace_context::note_peer(&format!("{}:{}", authority.0, authority.1), None);
        let upstream = rule
            .upstream
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("unresolved rule upstream"))?
            .resolved_proxy()?;
        let detail = event.detail.insert(
            serde_json::json!({"upstream": {"mode": if upstream.is_some() {"proxy"} else {"direct"}, "url": upstream.map(|proxy| &proxy.url)}}),
        );
        if let Some(resolved) = &rule.resolved {
            detail["origin"] = serde_json::to_value(&resolved.origin)?;
        }
        if websocket_attempt {
            detail["protocol"] = serde_json::json!("websocket");
        }
        let host = if authority.0.contains(':') {
            format!("[{}]", authority.0)
        } else {
            authority.0.clone()
        };
        let url = format!(
            "{}://{}:{}{}",
            scheme.as_str(),
            host,
            authority.1,
            route.path_and_query
        );
        let (parts, body) = request.into_parts();
        let outgoing =
            body::Outgoing::prepare(body, rule.signing.is_some(), &context.body_budget).await?;
        if let Some(signed) = &outgoing.signed {
            event.bytes_out = signed.len() as u64;
        }
        let mut headers = parts.headers;
        clean_headers(&mut headers);
        if handshake.is_some() {
            headers.insert("connection", "Upgrade".parse()?);
            headers.insert("upgrade", "websocket".parse()?);
        }
        headers.insert("host", format!("{host}:{}", authority.1).parse()?);
        // Snapshot before injection: credentials are never in the captured map at all.
        event.headers = Some(redact::snapshot(&headers, &written));
        firemage_request_signing::apply(
            context.secrets.as_ref(),
            &rule.headers,
            rule.signing.as_ref(),
            parts.method.as_str(),
            &url,
            &mut headers,
            outgoing.signed.as_deref().unwrap_or_default(),
        )
        .await?;
        // Body and credential preparation have their own budgets; start DNS/dial time afterward.
        let target = resolve::target(
            &authority.0,
            authority.1,
            &rule.allowed_ips,
            resolve::Scope::Public,
            upstream,
        )
        .await?;
        let mut stream = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            transport::connect(&target, upstream, context.secrets.as_ref()),
        )
        .await??;
        if let Some(credential) = &rule.client_identity {
            anyhow::ensure!(
                scheme == HttpScheme::Https,
                "client certificates require HTTPS"
            );
            let connector = context
                .client_identities
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("managed client credentials are unavailable"))?;
            stream = connector
                .connect(
                    crate::ClientIdentityRequest {
                        vm: context.vm.clone(),
                        credential: credential.clone(),
                        host: authority.0.clone(),
                        port: authority.1,
                        cancel: context.cancel.child_token(),
                    },
                    stream,
                )
                .await?;
        } else if scheme == HttpScheme::Https {
            stream = tokio::time::timeout(
                std::time::Duration::from_secs(15),
                transport::tls(
                    stream,
                    &authority.0,
                    rule.resolved
                        .as_ref()
                        .map_or(context.policy.upstream_ca_pem.as_deref(), |resolved| {
                            resolved.ca_pem.as_deref()
                        }),
                ),
            )
            .await??;
        }
        let (mut sender, connection) = hyper::client::conn::http1::Builder::new()
            .max_buf_size(32768)
            .handshake(TokioIo::new(crate::websocket::ResponseLimit::new(
                stream,
                handshake.is_some(),
            )))
            .await?;
        let cancel = context.cancel.child_token();
        let handshake_guard = cancel.clone().drop_guard();
        context.tasks.spawn(async move {
            tokio::select! {_ = cancel.cancelled()=>{},_ = connection.with_upgrades()=>{}}
        });
        let body::Outgoing {
            body, upload, held, ..
        } = outgoing;
        let progress = upload.as_ref().map(|upload| upload.bytes.clone());
        let mut outgoing = Request::builder()
            .method(parts.method)
            .uri(route.path_and_query.as_str())
            .body(body)?;
        *outgoing.headers_mut() = headers;
        let upstream = exchange::send(&mut sender, outgoing, upload, rule.upstream_timeout()).await;
        drop(held);
        if let Some(progress) = progress {
            event.bytes_out = progress.load(std::sync::atomic::Ordering::Relaxed);
        }
        let mut upstream = upstream?;
        firemage_trace_context::note_status(upstream.status().as_u16());
        if upstream.status() == hyper::StatusCode::SWITCHING_PROTOCOLS {
            let handshake = handshake
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("unsolicited protocol upgrade"))?;
            handshake.response(&upstream)?;
            handshake_guard.disarm();
            let upstream_upgrade = hyper::upgrade::on(&mut upstream);
            let (mut parts, _) = upstream.into_parts();
            clean_headers(&mut parts.headers);
            parts.headers.insert("connection", "Upgrade".parse()?);
            parts.headers.insert("upgrade", "websocket".parse()?);
            let idle = std::time::Duration::from_secs(
                rule.websocket
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing WebSocket rule"))?
                    .idle_timeout_secs
                    .into(),
            );
            crate::websocket::spawn(
                guest_upgrade.ok_or_else(|| anyhow::anyhow!("missing guest WebSocket upgrade"))?,
                upstream_upgrade,
                context.clone(),
                event.clone(),
                idle,
                deadline,
            );
            return Ok(Response::from_parts(
                parts,
                Full::new(bytes::Bytes::new())
                    .map_err(|never| match never {})
                    .boxed(),
            ));
        }
        handshake_guard.disarm();
        let (mut parts, body) = upstream.into_parts();
        super::headers::clean_response_headers(&mut parts.headers, is_head);
        let output = Response::from_parts(
            parts,
            body.map_err(|e| -> crate::http::BoxError { Box::new(e) })
                .boxed(),
        );
        Ok(output)
    }, |_| "upstream request failed");
    tokio::select! {
        _ = context.cancel.cancelled() => Err(anyhow::anyhow!("egress registration cancelled")),
        result = async { if websocket_attempt { tokio::time::timeout_at(deadline, work).await.map_err(|_| crate::timeout::UpstreamTimeout(rule.upstream_timeout()))? } else { work.await } } => result
    }
}
