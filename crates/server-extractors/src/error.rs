use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
/// Longest error text a request line carries.
const TEXT_MAX: usize = 256;

mod status;

pub struct Error(pub StatusCode, pub String);

// The client-visible message, so a traced unit can say why a handler failed.
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.1)
    }
}

/// The client-visible error message, attached to error responses for the request log.
#[derive(Clone)]
pub struct ErrorText(String);

impl ErrorText {
    /// At most 256 characters of `message`.
    pub fn new(message: &str) -> Self {
        Self(message.chars().take(TEXT_MAX).collect())
    }

    /// For extractor rejections, which quote the rejected input: quoted spans masked.
    pub fn masked(message: &str) -> Self {
        Self::new(&firemage_redact::mask_values(message))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self(status::of(&error), error.to_string())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let text = ErrorText::new(&self.1);
        let mut response = (self.0, Json(serde_json::json!({"error":self.1}))).into_response();
        response.extensions_mut().insert(text);
        response
    }
}
pub type Result<T> = std::result::Result<T, Error>;

// Keep extractor rejections and unknown routes consistent with API errors.
pub async fn json_errors(response: Response) -> Response {
    if !response.status().is_client_error() && !response.status().is_server_error()
        || response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .is_some_and(|value| {
                value
                    .to_str()
                    .is_ok_and(|value| value.starts_with("application/json"))
            })
    {
        return response;
    }
    let (parts, body) = response.into_parts();
    let status = parts.status;
    let bytes = axum::body::to_bytes(body, 65536).await.unwrap_or_default();
    let message = if bytes.is_empty() {
        status.canonical_reason().unwrap_or("request failed").into()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let text = ErrorText::masked(&message);
    let mut result = Error(status, message).into_response();
    result.extensions_mut().insert(text);
    for (name, value) in &parts.headers {
        if name != axum::http::header::CONTENT_TYPE && name != axum::http::header::CONTENT_LENGTH {
            result.headers_mut().append(name, value.clone());
        }
    }
    result
}
