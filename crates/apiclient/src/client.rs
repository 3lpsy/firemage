use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{ApiClientError, ApiFailure, ApiRequest, HttpTransport, Method, Transport};

/// Typed and JSON API client parameterized over a [`Transport`].
pub struct ApiClient<T = HttpTransport> {
    transport: T,
}

impl<T: Transport> ApiClient<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Sends one JSON request and returns the decoded JSON value (or `Value::Null` on `204`).
    pub async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        csrf: &str,
        if_match: Option<&str>,
    ) -> Result<Value, ApiClientError> {
        if let Err(error) = validate_path(path) {
            self.report_failure(method, path, &error, None);
            return Err(error);
        }
        let mut request = ApiRequest::new(method, path).with_csrf(csrf);
        if let Some(revision) = if_match {
            request = request.with_if_match(revision);
        }
        if let Some(body) = body {
            match serde_json::to_string(&body) {
                Ok(encoded) => request = request.with_body(encoded),
                Err(err) => {
                    let error = ApiClientError::Request(err.to_string());
                    self.report_failure(method, path, &error, None);
                    return Err(error);
                }
            }
        }
        self.execute(request).await
    }

    /// Sends a JSON `GET` request.
    pub async fn get_json(&self, path: &str) -> Result<Value, ApiClientError> {
        self.send_json(Method::Get, path, None, "", None).await
    }

    /// Sends a `GET` request and deserializes the response into `R`.
    pub async fn get<R: DeserializeOwned>(&self, path: &str) -> Result<R, ApiClientError> {
        let value = self.get_json(path).await?;
        serde_json::from_value(value).map_err(|_| {
            let error = ApiClientError::decode("");
            self.report_failure(Method::Get, path, &error, None);
            error
        })
    }

    /// Sends a typed JSON request and deserializes the response into `R`.
    pub async fn send_typed<B: Serialize, R: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        csrf: &str,
        if_match: Option<&str>,
    ) -> Result<R, ApiClientError> {
        let encoded = match body {
            Some(body) => Some(serde_json::to_value(body).map_err(|err| {
                let error = ApiClientError::Request(err.to_string());
                self.report_failure(method, path, &error, None);
                error
            })?),
            None => None,
        };
        let value = self
            .send_json(method, path, encoded, csrf, if_match)
            .await?;
        serde_json::from_value(value).map_err(|_| {
            let error = ApiClientError::decode("");
            self.report_failure(method, path, &error, None);
            error
        })
    }

    /// Executes a prepared [`ApiRequest`], decodes its JSON response, and reports failures once.
    pub async fn execute(&self, request: ApiRequest) -> Result<Value, ApiClientError> {
        let method = request.method;
        let path = request.path.clone();
        if let Err(error) = validate_path(&path) {
            self.report_failure(method, &path, &error, None);
            return Err(error);
        }
        let response = match self.transport.send(request).await {
            Ok(response) => response,
            Err(error) => {
                self.report_failure(method, &path, &error, None);
                return Err(error);
            }
        };
        if !(200..300).contains(&response.status) {
            let error = ApiClientError::from_response(response.status, &response.body);
            self.report_failure(method, &path, &error, Some(&response.body));
            return Err(error);
        }
        if response.status == 204 && response.body.trim().is_empty() {
            return Ok(Value::Null);
        }
        match serde_json::from_str::<Value>(&response.body) {
            Ok(value) => Ok(value),
            Err(_) => {
                let error = ApiClientError::decode(&response.body);
                self.report_failure(method, &path, &error, Some(&response.body));
                Err(error)
            }
        }
    }

    fn report_failure(
        &self,
        method: Method,
        path: &str,
        error: &ApiClientError,
        body: Option<&str>,
    ) {
        self.transport.report(&ApiFailure {
            method,
            path,
            error,
            body,
        });
    }
}

/// Only same-origin `/v1/` routes may leave the client; protocol-relative URLs are refused.
pub(crate) fn validate_path(path: &str) -> Result<(), ApiClientError> {
    if !path.starts_with("/v1/") || path.starts_with("//") {
        return Err(ApiClientError::Request("Invalid API path".to_owned()));
    }
    Ok(())
}
