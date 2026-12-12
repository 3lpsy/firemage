use super::transport::{self, Transport};
use crate::{
    App,
    error::{Error, Result},
    identity::Identity,
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header::ORIGIN},
};
use firemage_wire::ShellSessionDefinition;

/// `GET /v1/vms/{id}/shell/added-sessions`: sessions added to the VM, for administrators.
pub(crate) async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<ShellSessionDefinition>>> {
    identity.ensure_admin()?;
    // Same-origin browser GETs normally omit Origin; reject a foreign one when supplied.
    if headers.contains_key(ORIGIN) {
        transport::ensure_headers(&app, &headers, Transport::of(&identity))?;
    }
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(
        app.runtime.added_shell_sessions(&row.owner_id, &id).await?,
    ))
}

/// `POST /v1/vms/{id}/shell/added-sessions`: stores a named session that starts on first attach.
/// Browsers may define one: editing `web_terminal.sessions` already grants the same commands.
pub(crate) async fn add(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<ShellSessionDefinition>)> {
    identity.ensure_admin()?;
    transport::ensure_headers(&app, &headers, Transport::of(&identity))?;
    let session: ShellSessionDefinition = transport::json_body(&headers, &body)?;
    session
        .validate()
        .map_err(|error| Error(StatusCode::BAD_REQUEST, error.to_string()))?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    app.runtime
        .add_shell_session(&row.owner_id, &id, &session)
        .await?;
    record(&app, &identity, "vm.shell.add", &row.id, &session.name).await;
    Ok((StatusCode::CREATED, Json(session)))
}

/// `DELETE /v1/vms/{id}/shell/added-sessions/{name}`: kills it if running, then removes it.
pub(crate) async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    transport::ensure_headers(&app, &headers, Transport::of(&identity))?;
    firemage_guest_protocol::validate_session_name(&name)
        .map_err(|error| Error(StatusCode::BAD_REQUEST, error.to_string()))?;
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let deleted = app
        .runtime
        .delete_shell_session(&row.owner_id, &id, &name)
        .await;
    deleted.map_err(super::sessions::session_error)?;
    record(&app, &identity, "vm.shell.delete", &row.id, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

// Names are validated, so `{vm}/{name}` cannot be ambiguous; argv, user and cwd stay out.
async fn record(app: &App, identity: &Identity, action: &str, vm: &str, name: &str) {
    if let Err(error) = app.record(identity, action, &format!("{vm}/{name}")).await {
        tracing::warn!(
            vm,
            log_source = "shell",
            "recording shell activity failed: {error:#}"
        );
    }
}
