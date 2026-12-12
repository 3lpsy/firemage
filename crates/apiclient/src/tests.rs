use std::collections::VecDeque;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiClient, ApiClientError, ApiFailure, ApiRequest, ApiResponse, Method, Transport};

#[derive(Default)]
struct MockTransport {
    responses: Mutex<VecDeque<Result<ApiResponse, ApiClientError>>>,
    sent: Mutex<Vec<ApiRequest>>,
    reports: Mutex<Vec<(Method, String, String, bool)>>,
}

impl MockTransport {
    fn with_response(response: Result<ApiResponse, ApiClientError>) -> Self {
        let transport = Self::default();
        transport
            .responses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(response);
        transport
    }

    fn sent(&self) -> Vec<ApiRequest> {
        self.sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn reports(&self) -> Vec<(Method, String, String, bool)> {
        self.reports
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Transport for MockTransport {
    async fn send(&self, request: ApiRequest) -> Result<ApiResponse, ApiClientError> {
        self.sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request);
        self.responses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| Err(ApiClientError::transport_interrupted()))
    }

    fn report(&self, failure: &ApiFailure<'_>) {
        self.reports
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((
                failure.method,
                failure.path.to_owned(),
                failure.kind().to_owned(),
                failure.is_reportable(),
            ));
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct HostEcho {
    version: String,
}

#[tokio::test]
async fn sends_json_with_csrf_and_if_match_headers() {
    let transport = MockTransport::with_response(Ok(ApiResponse {
        status: 200,
        body: r#"{"version":"0.45.0"}"#.to_owned(),
    }));
    let client = ApiClient::new(transport);
    let body = HostEcho {
        version: "0.45.0".to_owned(),
    };
    let reply: HostEcho = client
        .send_typed(
            Method::Put,
            "/v1/vms/demo",
            Some(&body),
            "csrf-token",
            Some("rev-7"),
        )
        .await
        .unwrap();
    assert_eq!(reply, body);
    let sent = client.transport().sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, Method::Put);
    assert_eq!(sent[0].path, "/v1/vms/demo");
    assert_eq!(sent[0].csrf_token.as_deref(), Some("csrf-token"));
    assert_eq!(sent[0].if_match.as_deref(), Some("rev-7"));
    assert!(client.transport().reports().is_empty());
}

#[tokio::test]
async fn decodes_empty_no_content_as_null() {
    let transport = MockTransport::with_response(Ok(ApiResponse {
        status: 204,
        body: String::new(),
    }));
    let client = ApiClient::new(transport);
    let value = client
        .send_json(Method::Delete, "/v1/vms/demo", None, "csrf", None)
        .await
        .unwrap();
    assert_eq!(value, Value::Null);
}

#[tokio::test]
async fn rejects_paths_outside_v1_before_sending() {
    let client = ApiClient::new(MockTransport::default());
    for bad in [
        "https://example.com/v1/vms",
        "//evil.example/v1/vms",
        "/vms",
    ] {
        let error = client.get_json(bad).await.unwrap_err();
        assert_eq!(
            error,
            ApiClientError::Request("Invalid API path".to_owned())
        );
    }
    assert!(client.transport().sent().is_empty());
    assert_eq!(client.transport().reports().len(), 3);
    assert_eq!(client.transport().reports()[0].2, "local");
}

#[tokio::test]
async fn classifies_server_conflicts_auth_refusals_and_redirects() {
    let conflict = ApiClient::new(MockTransport::with_response(Ok(ApiResponse {
        status: 409,
        body: json!({"error": "revision mismatch"}).to_string(),
    })));
    let error = conflict
        .send_json(Method::Put, "/v1/vms/demo", None, "csrf", Some("rev-1"))
        .await
        .unwrap_err();
    assert!(error.is_conflict());
    assert_eq!(error.message(), "revision mismatch");
    assert_eq!(
        conflict.transport().reports(),
        vec![(
            Method::Put,
            "/v1/vms/demo".to_owned(),
            "server".to_owned(),
            true
        )]
    );

    let unauthorized = ApiClient::new(MockTransport::with_response(Ok(ApiResponse {
        status: 401,
        body: json!({"message": "Authentication required"}).to_string(),
    })));
    let error = unauthorized.get_json("/v1/vms").await.unwrap_err();
    assert!(error.is_unauthorized());
    assert_eq!(error.message(), "Authentication required");
    assert!(!unauthorized.transport().reports()[0].3);

    let redirected = ApiClient::new(MockTransport::with_response(Ok(ApiResponse {
        status: 302,
        body: String::new(),
    })));
    assert_eq!(
        redirected.get_json("/v1/vms").await.unwrap_err(),
        ApiClientError::Redirected
    );
}

#[tokio::test]
async fn reports_invalid_json_and_transport_interruptions() {
    let invalid = ApiClient::new(MockTransport::with_response(Ok(ApiResponse {
        status: 200,
        body: "<html>proxy error</html>".to_owned(),
    })));
    let error = invalid.get_json("/v1/host").await.unwrap_err();
    assert!(matches!(error, ApiClientError::Decode { .. }));
    assert_eq!(invalid.transport().reports()[0].2, "server");

    let dropped = ApiClient::new(MockTransport::with_response(Err(
        ApiClientError::transport_interrupted(),
    )));
    let error = dropped.get_json("/v1/host").await.unwrap_err();
    assert!(error.is_transport());
    assert_eq!(dropped.transport().reports()[0].2, "transport");
}
