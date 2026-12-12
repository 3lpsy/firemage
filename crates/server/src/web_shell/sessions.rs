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
use firemage_runtime::ShellSessionError;
use firemage_wire::ShellSession;

/// `GET /v1/vms/{id}/shell/sessions`: the VM's named sessions, for administrators.
pub(crate) async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<ShellSession>>> {
    identity.ensure_admin()?;
    // Same-origin browser GETs normally omit Origin; reject a foreign one when supplied.
    if headers.contains_key(ORIGIN) {
        transport::ensure_headers(&app, &headers, Transport::of(&identity))?;
    }
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let sessions = app.runtime.shell_sessions(&row.owner_id, &id).await;
    Ok(Json(sessions.map_err(session_error)?))
}

/// `DELETE /v1/vms/{id}/shell/sessions/{name}`: hangs up a named session, then kills what is left.
pub(crate) async fn kill(
    identity: Identity,
    State(app): State<App>,
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    transport::ensure_headers(&app, &headers, Transport::of(&identity))?;
    firemage_guest_protocol::validate_session_name(&name)
        .map_err(|error| Error(StatusCode::BAD_REQUEST, error.to_string()))?;
    if name == firemage_guest_protocol::RESERVED_SESSION {
        return Err(Error(
            StatusCode::CONFLICT,
            "use vm stop or vm shutdown to end the main workload".into(),
        ));
    }
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    let killed = app
        .runtime
        .kill_shell_session(&row.owner_id, &id, &name)
        .await;
    killed.map_err(session_error)?;
    // Names are validated, so the combined resource cannot be ambiguous.
    let resource = format!("{}/{name}", row.id);
    if let Err(error) = app.record(&identity, "vm.shell.kill", &resource).await {
        tracing::warn!(vm = %row.id, log_source = "shell", "recording shell activity failed: {error:#}");
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) fn session_error(error: anyhow::Error) -> Error {
    let status = match error.downcast_ref::<ShellSessionError>() {
        Some(ShellSessionError::NotFound) => StatusCode::NOT_FOUND,
        Some(ShellSessionError::OldGuest | ShellSessionError::Refused(_)) => StatusCode::CONFLICT,
        Some(ShellSessionError::Unavailable(_)) => StatusCode::BAD_GATEWAY,
        None => return Error::from(error),
    };
    Error(status, error.to_string())
}
