use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_TYPE, IF_MATCH};

use super::url::{base, join};
use crate::{ApiClientError, ApiRequest, ApiResponse, Method, Transport};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// HTTP transport over `reqwest` and rustls for native callers and tests.
pub struct HttpTransport {
    http: reqwest::Client,
    base: String,
}

impl HttpTransport {
    pub fn new(base_url: &str) -> Result<Self, ApiClientError> {
        // The API never answers with redirects; surface redirects directly like browser fetch.
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(transport)?;
        Ok(Self {
            http,
            base: base(base_url),
        })
    }
}

impl Transport for HttpTransport {
    async fn send(&self, request: ApiRequest) -> Result<ApiResponse, ApiClientError> {
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut builder = self
            .http
            .request(method, join(&self.base, &request.path))
            .header(ACCEPT, "application/json");
        if let Some(token) = &request.csrf_token {
            builder = builder.header("X-CSRF-Token", token);
        }
        if let Some(revision) = &request.if_match {
            builder = builder.header(IF_MATCH, format!("\"{revision}\""));
        }
        if let Some(body) = request.body {
            builder = builder.header(CONTENT_TYPE, "application/json").body(body);
        }
        let response = builder.send().await.map_err(transport)?;
        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(|_| read_interrupted(status))?;
        Ok(ApiResponse { status, body })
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

// Drop the URL from reqwest error text so callers logging the error never leak query strings.
fn transport(error: reqwest::Error) -> ApiClientError {
    ApiClientError::Transport(error.without_url().to_string())
}
