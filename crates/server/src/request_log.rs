use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    middleware::Next,
    response::Response,
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use tracing::{Instrument, Level};

/// Longest error text a request line carries.
const TEXT_MAX: usize = 256;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The client-visible error message, attached to error responses for the request log.
#[derive(Clone)]
pub(crate) struct ErrorText(String);

impl ErrorText {
    /// At most 256 characters of `message`.
    pub(crate) fn new(message: &str) -> Self {
        Self(message.chars().take(TEXT_MAX).collect())
    }

    /// For extractor rejections, which quote the rejected input: quoted spans masked.
    pub(crate) fn masked(message: &str) -> Self {
        Self::new(&firemage_redact::mask_values(message))
    }
}

/// Set by the `Identity` extractor so the completion line knows the caller authenticated.
#[derive(Clone, Default)]
struct Caller(Arc<OnceLock<()>>);

/// Records the authenticated user on the request span and for the completion line.
pub(crate) fn record_user(parts: &Parts, user: &str) {
    tracing::Span::current().record("user", user);
    if let Some(caller) = parts.extensions.get::<Caller>() {
        let _ = caller.0.set(());
    }
}

/// Outermost middleware: one `http` span per request (id, method, matched route, user) and one
/// completion line. Never logs the query string, path parameters, headers or bodies.
pub(crate) async fn log_requests(mut request: Request, next: Next) -> Response {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("fallback", MatchedPath::as_str)
        .to_owned();
    mark_sensitive(request.headers_mut(), &INBOUND);
    let caller = Caller::default();
    request.extensions_mut().insert(caller.clone());
    let span = tracing::info_span!(
        "http",
        id,
        method = %method,
        route = %route,
        user = tracing::field::Empty
    );
    let started = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    mark_sensitive(response.headers_mut(), &[header::SET_COOKIE]);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let status = response.status().as_u16();
    let error = response
        .extensions()
        .get::<ErrorText>()
        .map(|text| firemage_redact::scrub(&text.0).into_owned());
    let error = error.as_deref().unwrap_or("");
    let _entered = span.enter();
    match level(&method, response.status(), caller.0.get().is_some()) {
        Level::ERROR => tracing::error!(status, elapsed_ms, error, "request failed"),
        Level::WARN => tracing::warn!(status, elapsed_ms, error, "request failed"),
        Level::INFO => tracing::info!(status, elapsed_ms, "request"),
        _ => tracing::debug!(status, elapsed_ms, error, "request"),
    }
    response
}

/// Server faults at error. A rejected change by an authenticated user at warn: unclassified
/// errors are 400s, so real failures show there. Anything an anonymous client can repeat
/// (401, 404, 429, malformed bodies) and every read stays at debug.
fn level(method: &Method, status: StatusCode, is_authenticated: bool) -> Level {
    let is_mutation = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    match status.as_u16() {
        500.. => Level::ERROR,
        401 | 403 | 404 | 405 | 429 => Level::DEBUG,
        400 | 422 if is_authenticated => Level::WARN,
        400..=499 if is_authenticated && is_mutation => Level::INFO,
        200..=399 if status != StatusCode::SWITCHING_PROTOCOLS && is_mutation => Level::INFO,
        _ => Level::DEBUG,
    }
}

/// Request headers that carry credentials: bearer tokens, the session cookie, the CSRF token
/// and the web shell ticket.
const INBOUND: [header::HeaderName; 5] = [
    header::AUTHORIZATION,
    header::COOKIE,
    header::PROXY_AUTHORIZATION,
    header::SEC_WEBSOCKET_PROTOCOL,
    header::HeaderName::from_static("x-csrf-token"),
];

/// Sensitive values never print in `Debug`, even under `RUST_LOG=trace`, and HTTP/2 never
/// indexes them.
fn mark_sensitive(headers: &mut HeaderMap, names: &[header::HeaderName]) {
    for name in names {
        if let header::Entry::Occupied(mut entry) = headers.entry(name) {
            entry.iter_mut().for_each(|value| value.set_sensitive(true));
        }
    }
}
