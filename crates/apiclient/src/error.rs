use serde_json::Value;

/// Longest server error body retained for telemetry reporting.
const BODY_LIMIT: usize = 2048;

/// Failure returned by [`crate::ApiClient`] or a [`crate::Transport`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiClientError {
    /// Server rejected the request with an error status and message.
    #[error("{message} (HTTP {status})")]
    Api {
        status: u16,
        message: String,
        body: Option<String>,
    },
    /// Failure status without a parseable error message.
    #[error("Request failed (HTTP {0})")]
    Status(u16),
    /// No complete response arrived; a mutation may still have reached the server.
    #[error("{0}")]
    Transport(String),
    /// Redirect answered in place of the API, such as an upstream sign-in wall.
    #[error("Sign-in required; reload the page to sign in again")]
    Redirected,
    /// Success status whose body was not valid JSON.
    #[error("Server returned invalid JSON")]
    Decode { body: Option<String> },
    /// Refused locally before sending.
    #[error("{0}")]
    Request(String),
}

impl ApiClientError {
    /// Classifies a non-2xx HTTP response into a structured error.
    pub fn from_response(status: u16, body: &str) -> Self {
        // Status 0 is how browser fetch surfaces a blocked manual redirect.
        if status == 0 || (300..400).contains(&status) {
            return Self::Redirected;
        }
        let clipped = clip_body(body);
        if let Ok(value) = serde_json::from_str::<Value>(body)
            && let Some(message) = value["error"].as_str().or(value["message"].as_str())
        {
            return Self::Api {
                status,
                message: message.to_owned(),
                body: clipped,
            };
        }
        Self::Api {
            status,
            message: "Request failed".to_owned(),
            body: clipped,
        }
    }

    pub fn decode(body: &str) -> Self {
        Self::Decode {
            body: clip_body(body),
        }
    }

    pub fn transport_interrupted() -> Self {
        Self::Transport(
            "Connection to Firemage was interrupted. Check the current state before retrying."
                .to_owned(),
        )
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } | Self::Status(status) => Some(*status),
            _ => None,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Api { message, .. } => message.clone(),
            Self::Status(_) => "Request failed".to_owned(),
            other => other.to_string(),
        }
    }

    pub fn body(&self) -> Option<&str> {
        match self {
            Self::Api { body, .. } | Self::Decode { body } => body.as_deref(),
            _ => None,
        }
    }

    pub fn is_transport(&self) -> bool {
        matches!(self, Self::Transport(_))
    }

    pub fn is_conflict(&self) -> bool {
        self.status() == Some(409)
    }

    pub fn is_unauthorized(&self) -> bool {
        self.status() == Some(401)
    }

    pub fn is_forbidden(&self) -> bool {
        self.status() == Some(403)
    }

    pub fn is_not_found(&self) -> bool {
        self.status() == Some(404)
    }
}

fn clip_body(body: &str) -> Option<String> {
    if body.is_empty() {
        return None;
    }
    let end = body
        .char_indices()
        .nth(BODY_LIMIT)
        .map_or(body.len(), |(index, _)| index);
    Some(body[..end].to_owned())
}
