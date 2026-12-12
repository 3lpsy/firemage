use gloo_net::http::{Method as HttpMethod, RequestBuilder};
use web_sys::{RequestCredentials, RequestRedirect};

use super::url::{base, join};
use crate::{ApiClientError, ApiRequest, ApiResponse, Method, Transport};

/// HTTP transport through the browser's `fetch` with same-origin HttpOnly cookies.
pub struct HttpTransport {
    base: String,
}

impl HttpTransport {
    pub fn new(base_url: &str) -> Result<Self, ApiClientError> {
        Ok(Self {
            base: base(base_url),
        })
    }

    /// Targets the page's own origin; only meaningful in a browser.
    pub fn same_origin() -> Self {
        Self {
            base: String::new(),
        }
    }

    /// Streams a browser `Blob` directly without copying bytes into WASM linear memory.
    pub async fn send_blob(
        &self,
        method: Method,
        path: &str,
        blob: &web_sys::Blob,
        csrf: &str,
    ) -> Result<ApiResponse, ApiClientError> {
        let mut builder = RequestBuilder::new(&join(&self.base, path))
            .method(http_method(method))
            .credentials(RequestCredentials::SameOrigin)
            .redirect(RequestRedirect::Manual)
            .header("Accept", "application/json")
            .header("Content-Type", "application/octet-stream");
        if !csrf.is_empty() {
            builder = builder.header("X-CSRF-Token", csrf);
        }
        let request = builder
            .body(blob.clone())
            .map_err(|error| ApiClientError::Request(error.to_string()))?;
        let response = request
            .send()
            .await
            .map_err(|_| ApiClientError::transport_interrupted())?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|_| read_interrupted(status))?;
        Ok(ApiResponse { status, body })
    }
}

impl Transport for HttpTransport {
    async fn send(&self, request: ApiRequest) -> Result<ApiResponse, ApiClientError> {
        let mut builder = RequestBuilder::new(&join(&self.base, &request.path))
            .method(http_method(request.method))
            .credentials(RequestCredentials::SameOrigin)
            .redirect(RequestRedirect::Manual)
            .header("Accept", "application/json");
        if let Some(token) = &request.csrf_token {
            builder = builder.header("X-CSRF-Token", token);
        }
        if let Some(revision) = &request.if_match {
            builder = builder.header("If-Match", &format!("\"{revision}\""));
        }
        let request = match request.body {
            Some(body) => builder
                .header("Content-Type", "application/json")
                .body(body),
            None => builder.build(),
        }
        .map_err(|error| ApiClientError::Request(error.to_string()))?;
        let response = request
            .send()
            .await
            .map_err(|_| ApiClientError::transport_interrupted())?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|_| read_interrupted(status))?;
        Ok(ApiResponse { status, body })
    }
}

fn http_method(method: Method) -> HttpMethod {
    match method {
        Method::Get => HttpMethod::GET,
        Method::Post => HttpMethod::POST,
        Method::Put => HttpMethod::PUT,
        Method::Patch => HttpMethod::PATCH,
        Method::Delete => HttpMethod::DELETE,
    }
}

fn read_interrupted(status: u16) -> ApiClientError {
    if !(200..300).contains(&status) {
        ApiClientError::Api {
            status,
            message: "The server rejected the request, but its response could not be read"
                .to_owned(),
            body: None,
        }
    } else {
        ApiClientError::transport_interrupted()
    }
}
