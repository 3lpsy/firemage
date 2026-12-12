//! Same-origin transport adapting `firemage-apiclient` to browser fetch and RUM reporting.

use firemage_apiclient::{ApiClientError, ApiFailure, ApiRequest, ApiResponse, Method, Transport};

/// Carries browser requests against the page's own origin and reports failures to RUM.
pub struct WebTransport {
    http: Http,
}

impl WebTransport {
    pub fn same_origin() -> Self {
        Self {
            http: Http::same_origin(),
        }
    }

    pub(crate) async fn send_blob(
        &self,
        method: Method,
        path: &str,
        blob: &web_sys::Blob,
        csrf: &str,
    ) -> Result<ApiResponse, ApiClientError> {
        self.http.send_blob(method, path, blob, csrf).await
    }
}

impl Transport for WebTransport {
    async fn send(&self, request: ApiRequest) -> Result<ApiResponse, ApiClientError> {
        self.http.send(request).await
    }

    fn report(&self, failure: &ApiFailure<'_>) {
        if !failure.is_reportable() {
            return;
        }
        firemage_webui_logging::error!(
            error_kind = failure.kind(),
            http_status = failure.error.status().unwrap_or(0),
            http_method = failure.method.as_str(),
            url = failure.path,
            server_error = failure.body,
            "{}",
            failure.error.message()
        );
    }
}

#[cfg(target_arch = "wasm32")]
use firemage_apiclient::HttpTransport as Http;

/// Host builds test pure logic only; network calls require a browser origin.
#[cfg(not(target_arch = "wasm32"))]
struct Http;

#[cfg(not(target_arch = "wasm32"))]
impl Http {
    fn same_origin() -> Self {
        Self
    }

    async fn send_blob(
        &self,
        _method: Method,
        _path: &str,
        _blob: &web_sys::Blob,
        _csrf: &str,
    ) -> Result<ApiResponse, ApiClientError> {
        Err(ApiClientError::Transport(
            "the web client runs in a browser only".to_owned(),
        ))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Transport for Http {
    async fn send(&self, _request: ApiRequest) -> Result<ApiResponse, ApiClientError> {
        Err(ApiClientError::Transport(
            "the web client runs in a browser only".to_owned(),
        ))
    }
}
