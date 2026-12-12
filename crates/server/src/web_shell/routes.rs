use super::{
    tickets::Ticket,
    transport::{self, Transport},
};
use crate::{
    App,
    error::{Error, Result},
    identity::Identity,
};
use axum::{
    Json,
    extract::{Path, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use firemage_wire::{ShellAttachRequest, VmSpec, WebShellSession};
use opentelemetry::context::FutureExt;
use tracing::Instrument;

/// Mints a 30 s single-use ticket bound to the caller, VM, transport and request.
pub(crate) async fn create(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<WebShellSession>> {
    identity.ensure_admin()?;
    let transport = Transport::of(&identity);
    transport::ensure_headers(&app, &headers, transport)?;
    let request = transport::attach_request(&headers, &body)?;
    transport::ensure_request(transport, &request)?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    app.runtime
        .ensure_shell_access(&row.owner_id, &id, &request.target())
        .await?;
    ensure_launch(&app, &row, &request).await?;
    let token = app
        .shell
        .insert(Ticket {
            owner: identity.user.id,
            credential: identity.credential.id,
            vm: id.clone(),
            transport,
            request,
            created: std::time::Instant::now(),
        })
        .ok_or_else(|| {
            tracing::warn!(vm = %id, "shell ticket limit reached");
            Error(
                StatusCode::TOO_MANY_REQUESTS,
                "too many pending shell sessions".into(),
            )
        })?;
    tracing::info!(vm = %id, transport = ?transport, "shell ticket issued");
    Ok(Json(WebShellSession {
        url: format!("/v1/vms/{id}/shell/ws"),
        ticket: token,
    }))
}
pub(crate) async fn connect(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    identity.ensure_admin()?;
    let transport = Transport::of(&identity);
    transport::ensure_headers(&app, &headers, transport)?;
    let token = protocol_ticket(&headers)?;
    let ticket = app.shell.take(token).ok_or_else(|| {
        tracing::info!(vm = %id, reason = "unknown_or_expired", "shell ticket rejected");
        Error(
            StatusCode::FORBIDDEN,
            "invalid or expired shell ticket".into(),
        )
    })?;
    if !ticket.is_bound_to(&identity.user.id, &identity.credential.id, &id, transport) {
        tracing::info!(vm = %id, reason = "binding", "shell ticket rejected");
        return Err(Error(
            StatusCode::FORBIDDEN,
            "shell ticket does not match this session, VM or transport".into(),
        ));
    }
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let target = ticket.request.target();
    app.runtime
        .ensure_shell_access(&row.owner_id, &id, &target)
        .await?;
    let permit = app
        .shell
        .sessions
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            tracing::warn!(vm = %id, "shell session limit reached");
            Error(
                StatusCode::TOO_MANY_REQUESTS,
                "too many active shell sessions".into(),
            )
        })?;
    let request = ticket.request;
    let span =
        tracing::info_span!("shell", vm = %id, log_source = "shell", user = %identity.user.id);
    let failed = span.clone();
    let updates = app.updates.clone();
    let tracked = updates.session();
    // The upgraded socket runs in its own task: carry the request's trace into the session.
    let parent = opentelemetry::Context::current();
    Ok(ws
        .protocols([super::flow::PROTOCOL, "firemage-shell"])
        .max_message_size(firemage_guest_protocol::MAX_FRAME_BYTES)
        .max_frame_size(firemage_guest_protocol::MAX_FRAME_BYTES)
        .on_failed_upgrade(move |error| {
            failed.in_scope(|| tracing::warn!(%error, "shell upgrade failed"));
        })
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            // Recorded once upgraded as `{vm}` or `{vm}/{session}` (`main` included); argv and
            // user stay out.
            let resource = match target.session() {
                Some(name) => format!("{}/{name}", row.id),
                None => row.id.clone(),
            };
            if let Err(error) = app.record(&identity, "vm.shell", &resource).await {
                tracing::warn!(vm = %row.id, log_source = "shell", "recording shell activity failed: {error:#}");
            }
            let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::ShellSession)
                .with_vm(&row.id);
            let relay = super::relay::run(socket, app, row, identity.credential, request, permit);
            let session = async {
                tokio::select! {
                    _ = relay => {},
                    _ = updates.stopped() => {},
                }
            };
            unit.run(session).instrument(span).with_context(parent).await;
        }))
}

// Refuses overrides of a configured or added session before the upgrade; the relay resolves
// again against the spec and sessions it locks, which may have changed since.
async fn ensure_launch(
    app: &App,
    row: &firemage_orm::vms::Model,
    request: &ShellAttachRequest,
) -> Result<()> {
    let spec: VmSpec = serde_json::from_str(&row.spec).map_err(anyhow::Error::from)?;
    if let Some(terminal) = &spec.web_terminal {
        let added = app
            .runtime
            .added_shell_sessions(&row.owner_id, &row.id)
            .await?;
        terminal
            .launch(request, &added)
            .map_err(|error| Error(StatusCode::BAD_REQUEST, error.to_string()))?;
    }
    Ok(())
}

pub(super) fn protocol_ticket(headers: &HeaderMap) -> Result<&str> {
    let mut protocols = headers
        .get_all("sec-websocket-protocol")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim);
    match (protocols.next(), protocols.next(), protocols.next()) {
        (Some("firemage-shell" | super::flow::PROTOCOL), Some(token), None)
            if token.len() == 73
                && token
                    .strip_prefix("fm_shell_")
                    .is_some_and(|suffix| suffix.bytes().all(|byte| byte.is_ascii_hexdigit())) =>
        {
            Ok(token)
        }
        _ => Err(Error(
            StatusCode::FORBIDDEN,
            "shell connection protocols are invalid".into(),
        )),
    }
}
