use crate::{ApiClientError, ApiFailure, ApiRequest, ApiResponse};

/// Carries one API request to a server or an in-memory mock.
pub trait Transport {
    fn send(
        &self,
        request: ApiRequest,
    ) -> impl Future<Output = Result<ApiResponse, ApiClientError>>;

    /// Hears every failed call once after the error is classified.
    fn report(&self, _failure: &ApiFailure<'_>) {}
}
