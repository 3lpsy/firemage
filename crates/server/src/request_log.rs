use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    middleware::Next,
    response::Response,
};
use firemage_trace_context::{count_statements, note_statements};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use tracing::{Instrument, Level};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Set by the `Identity` extractor so the completion line knows the caller authenticated.
#[derive(Clone, Default)]
struct Caller(Arc<OnceLock<()>>);

/// Records the authenticated user on the request's spans and for the completion line.
pub(crate) fn record_user(parts: &Parts, user: &str) {
    firemage_trace_context::note_actor(user);
    if let Some(caller) = parts.extensions.get::<Caller>() {
        let _ = caller.0.set(());
    }
}

/// One `http` span per request (id, method, matched route, user, trace) and one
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
        user = tracing::field::Empty,
        vm = tracing::field::Empty,
        trace_id = tracing::field::Empty,
    );
    // With trace export on, a line names its trace so the two can be found from each other.
    if let Some(identity) = firemage_trace_context::current_identity() {
        span.record("trace_id", identity.trace_id.as_str());
    }
    let started = Instant::now();
    // Counts and time only: enough to tell a slow handler from a slow database.
    let (mut response, db) = count_statements(next.run(request))
        .instrument(span.clone())
        .await;
    note_statements(db);
    let (db_statements, db_ms) = (db.count, db.elapsed_ms());
    mark_sensitive(response.headers_mut(), &[header::SET_COOKIE]);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let status = response.status().as_u16();
    let error = response
        .extensions()
        .get::<firemage_server_extractors::ErrorText>()
        .map(|text| firemage_redact::scrub(text.as_str()).into_owned());
    let error = error.as_deref().unwrap_or("");
    let _entered = span.enter();
    match level(&method, response.status(), caller.0.get().is_some()) {
        Level::ERROR => tracing::error!(
            status,
            elapsed_ms,
            db_statements,
            db_ms,
            error,
            "request failed"
        ),
        Level::INFO => tracing::info!(status, elapsed_ms, db_statements, db_ms, "request"),
        // Polling reads would crowd out a VM's history; only their failures reach its log.
        _ if is_read(&method) && response.status().is_success() => {
            tracing::debug!(
                status,
                elapsed_ms,
                db_statements,
                db_ms,
                vm_log = false,
                "request"
            )
        }
        _ => tracing::debug!(status, elapsed_ms, db_statements, db_ms, error, "request"),
    }
    response
}

/// Server faults, unplanned errors included, at error. A change an authenticated user sent and
/// the server refused at info. Anything an anonymous client can repeat (401, 404, 429,
/// malformed bodies) and every read stays at debug.
fn level(method: &Method, status: StatusCode, is_authenticated: bool) -> Level {
    let is_mutation = !is_read(method);
    match status.as_u16() {
        500.. => Level::ERROR,
        401 | 403 | 404 | 405 | 429 => Level::DEBUG,
        400..=499 if is_authenticated && is_mutation => Level::INFO,
        200..=399 if status != StatusCode::SWITCHING_PROTOCOLS && is_mutation => Level::INFO,
        _ => Level::DEBUG,
    }
}

fn is_read(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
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
