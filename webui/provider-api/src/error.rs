/// A failed request with its HTTP status; 0 when no response arrived or a session change voided it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
    transport: bool,
}
impl ApiError {
    pub(crate) fn local(message: impl ToString) -> Self {
        Self {
            status: 0,
            message: message.to_string(),
            transport: false,
        }
    }
    /// An interrupted network exchange; the server may still have handled the request.
    pub fn transport() -> Self {
        Self {
            status: 0,
            message:
                "Connection to Firemage was interrupted. Check the current state before retrying."
                    .into(),
            transport: true,
        }
    }
    /// A completed server rejection, distinct from an interrupted transport.
    pub fn http(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            transport: false,
        }
    }
    pub(crate) fn interrupted(generation: u64, status: Option<u16>) -> Self {
        if !crate::session::is_current(generation) {
            Self::local("Session changed; retry the request")
        } else if let Some(status) = status.filter(|status| !(200..300).contains(status)) {
            Self::http(
                status,
                "The server rejected the request, but its response could not be read",
            )
        } else {
            Self::transport()
        }
    }
    /// No complete response arrived; a mutation may still have reached the server.
    pub fn is_transport(&self) -> bool {
        self.transport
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
