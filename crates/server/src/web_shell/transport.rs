use crate::{
    App,
    error::{Error, Result},
    identity::Identity,
};
use axum::http::{
    HeaderMap, StatusCode,
    header::{CONTENT_TYPE, ORIGIN},
};
use firemage_wire::ShellAttachRequest;

/// How a ticket was minted; it can only be redeemed over the same transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Transport {
    /// Cookie session: same-origin checks, no overrides.
    Browser,
    /// `Authorization: Bearer`, which a browser cannot attach to a WebSocket.
    Bearer,
}
impl Transport {
    pub(super) fn of(identity: &Identity) -> Self {
        if identity.is_bearer() {
            Self::Bearer
        } else {
            Self::Browser
        }
    }
}

/// Browser callers must be same-origin; bearer callers need no Origin but may not send a foreign one.
pub(super) fn ensure_headers(app: &App, headers: &HeaderMap, transport: Transport) -> Result<()> {
    match transport {
        Transport::Browser => crate::browser::ensure_origin(app, headers),
        Transport::Bearer if headers.contains_key(ORIGIN) => {
            crate::browser::ensure_origin(app, headers)
        }
        Transport::Bearer => Ok(()),
    }
}

/// Command and user overrides need bearer authentication (CLI or API client), never the web UI.
pub(super) fn ensure_request(transport: Transport, request: &ShellAttachRequest) -> Result<()> {
    if transport == Transport::Browser && request.is_override() {
        return Err(Error(
            StatusCode::BAD_REQUEST,
            "shell command and user overrides are not available from the web UI".into(),
        ));
    }
    request
        .validate()
        .map_err(|error| Error(StatusCode::BAD_REQUEST, error.to_string()))
}

/// The ticket request. An empty body means the defaults whatever its content type, as phase 1
/// clients send; anything else must be JSON.
pub(super) fn attach_request(headers: &HeaderMap, body: &[u8]) -> Result<ShellAttachRequest> {
    if body.is_empty() {
        return Ok(ShellAttachRequest::default());
    }
    json_body(headers, body)
}

/// A JSON shell request body; another content type is refused, which also blocks form posts.
pub(super) fn json_body<T: serde::de::DeserializeOwned>(
    headers: &HeaderMap,
    body: &[u8],
) -> Result<T> {
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(Error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "shell requests must be JSON".into(),
        ));
    }
    serde_json::from_slice(body).map_err(|error| {
        Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("invalid shell request: {error}"),
        )
    })
}
