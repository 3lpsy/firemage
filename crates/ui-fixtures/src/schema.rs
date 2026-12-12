//! Wire schema for `uishot` fixture bundles.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current `uishot` fixture schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Full fixture bundle emitted by `--all` or no arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixtureBundle {
    pub schema_version: u32,
    pub base_path: String,
    pub scenarios: BTreeMap<String, Scenario>,
}

/// One mocked browser state and its API route responses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub description: String,
    pub cookies: BTreeMap<String, String>,
    pub local_storage: BTreeMap<String, String>,
    pub clock_epoch_ms: i64,
    pub routes: Vec<Route>,
    pub sse: Vec<SseEvent>,
}

/// One mocked HTTP response serialized from real wire types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_contains: Option<String>,
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

impl Route {
    /// Builds a `200 OK` JSON `GET` route from any serializable wire DTO.
    pub fn get_ok<T: Serialize>(
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Self::ok("GET", path, data)
    }

    /// Builds a `200 OK` JSON `POST` route from any serializable wire DTO.
    pub fn post_ok<T: Serialize>(
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Self::ok("POST", path, data)
    }

    /// Builds a `200 OK` JSON `PUT` route from any serializable wire DTO.
    pub fn put_ok<T: Serialize>(
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Self::ok("PUT", path, data)
    }

    /// Builds a `200 OK` JSON `PATCH` route from any serializable wire DTO.
    pub fn patch_ok<T: Serialize>(
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Self::ok("PATCH", path, data)
    }

    /// Builds a `200 OK` JSON `DELETE` route from any serializable wire DTO.
    pub fn delete_ok<T: Serialize>(
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Self::ok("DELETE", path, data)
    }

    /// Builds a JSON error `GET` route matching Firemage's `{"error": ...}` error body.
    pub fn get_error(
        path: impl Into<String>,
        status: u16,
        message: &str,
    ) -> Result<Self, serde_json::Error> {
        Self::error("GET", path, status, message)
    }

    /// Builds a JSON error route for any HTTP method.
    pub fn error(
        method: &str,
        path: impl Into<String>,
        status: u16,
        message: &str,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            method: method.to_owned(),
            path: path.into(),
            body_contains: None,
            status,
            headers: json_headers(),
            body: serde_json::to_value(ApiErrorBody { error: message })?,
        })
    }

    /// Restricts this route to requests whose body contains `needle`.
    pub fn with_body_contains(mut self, needle: impl Into<String>) -> Self {
        self.body_contains = Some(needle.into());
        self
    }

    fn ok<T: Serialize>(
        method: &str,
        path: impl Into<String>,
        data: &T,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            method: method.to_owned(),
            path: path.into(),
            body_contains: None,
            status: 200,
            headers: json_headers(),
            body: serde_json::to_value(data)?,
        })
    }
}

/// Browser session shape returned by `GET /v1/browser/session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSession {
    pub user: Option<BrowserUser>,
    pub csrf_token: Option<String>,
    pub password_enabled: bool,
    pub oidc_enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub session_expired: bool,
    pub rum: Option<Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Signed-in user slice embedded inside [`BrowserSession`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserUser {
    pub id: String,
    pub username: String,
    pub admin: bool,
}

/// One mocked server-sent event; empty unless a scenario streams log updates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SseEvent {
    pub path: String,
    pub event: String,
    pub data: Value,
    pub delay_ms: u64,
}

#[derive(Serialize)]
struct ApiErrorBody<'a> {
    error: &'a str,
}

fn json_headers() -> BTreeMap<String, String> {
    BTreeMap::from([("content-type".to_owned(), "application/json".to_owned())])
}
