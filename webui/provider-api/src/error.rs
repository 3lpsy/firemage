/// Why a request failed; it decides whether the failure reaches the error channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Local,
    Stale,
    Transport,
    Server,
    Decode,
}

/// The longest server body kept for the error channel.
const BODY_LIMIT: usize = 2048;

/// A failed request with its HTTP status; 0 when no response arrived or a session change voided it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
    kind: Kind,
    body: Option<String>,
}
impl ApiError {
    fn new(kind: Kind, status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            kind,
            body: None,
        }
    }
    pub(crate) fn local(message: impl ToString) -> Self {
        Self::new(Kind::Local, 0, message.to_string())
    }
    /// A response from before the latest sign-in or sign-out; the caller retries.
    pub(crate) fn stale() -> Self {
        Self::new(Kind::Stale, 0, "Session changed; retry the request")
    }
    /// An interrupted network exchange; the server may still have handled the request.
    pub fn transport() -> Self {
        Self::new(
            Kind::Transport,
            0,
            "Connection to Firemage was interrupted. Check the current state before retrying.",
        )
    }
    /// A completed server rejection, distinct from an interrupted transport.
    pub fn http(status: u16, message: impl Into<String>) -> Self {
        Self::new(Kind::Server, status, message)
    }
    /// A successful status whose body is not the JSON the API promises.
    pub(crate) fn decode(body: &str) -> Self {
        Self::new(Kind::Decode, 0, "Server returned invalid JSON").with_body(body)
    }
    pub(crate) fn with_body(mut self, body: &str) -> Self {
        let end = body
            .char_indices()
            .nth(BODY_LIMIT)
            .map_or(body.len(), |(index, _)| index);
        self.body = (!body.is_empty()).then(|| body[..end].to_owned());
        self
    }
    pub(crate) fn interrupted(generation: u64, status: Option<u16>) -> Self {
        if !crate::session::is_current(generation) {
            Self::stale()
        } else if let Some(status) = status.filter(|status| !(200..300).contains(status)) {
            Self::http(
                status,
                "The server rejected the request, but its response could not be read",
            )
        } else {
            Self::transport()
        }
    }
    /// Send a failure to the error channel with its request; a sign-in (401) or permission (403) refusal stays local.
    pub(crate) fn report(&self, method: &str, path: &str) {
        let error_kind = match self.kind {
            Kind::Transport => "transport",
            Kind::Server if matches!(self.status, 401 | 403) => return,
            Kind::Server | Kind::Decode => "server",
            Kind::Local => "local",
            Kind::Stale => return,
        };
        firemage_webui_logging::error!(
            error_kind,
            http_status = self.status,
            http_method = method,
            url = path,
            server_error = self.body.as_deref(),
            "{}",
            self.message
        );
    }
    /// No complete response arrived; a mutation may still have reached the server.
    pub fn is_transport(&self) -> bool {
        self.kind == Kind::Transport
    }
    /// The resource changed since the caller read it (HTTP 409).
    pub fn is_conflict(&self) -> bool {
        self.status == 409
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.status == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "{} (HTTP {})", self.message, self.status)
        }
    }
}
impl From<ApiError> for String {
    fn from(error: ApiError) -> Self {
        error.to_string()
    }
}
