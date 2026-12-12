use crate::{ApiClientError, Method};

/// Failure metadata handed to [`crate::Transport::report`] for telemetry.
#[derive(Debug)]
pub struct ApiFailure<'a> {
    pub method: Method,
    pub path: &'a str,
    pub error: &'a ApiClientError,
    pub body: Option<&'a str>,
}

impl ApiFailure<'_> {
    /// Where the failure originated: `server`, `transport`, or `local`.
    pub fn kind(&self) -> &'static str {
        match self.error {
            ApiClientError::Api { .. }
            | ApiClientError::Status(_)
            | ApiClientError::Redirected
            | ApiClientError::Decode { .. } => "server",
            ApiClientError::Transport(_) => "transport",
            ApiClientError::Request(_) => "local",
        }
    }

    /// Sign-in (401) and permission (403) refusals stay local instead of paging telemetry.
    pub fn is_reportable(&self) -> bool {
        !matches!(self.error.status(), Some(401 | 403))
    }
}
