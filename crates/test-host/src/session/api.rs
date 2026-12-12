//! A JSON client for the session's HTTPS API that trusts only the session certificate.

use super::Session;
use anyhow::{Context, bail};
use reqwest::{
    Method,
    blocking::{Client, RequestBuilder},
};
use serde_json::Value;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone)]
pub struct Api {
    base: String,
    client: Client,
    token: Option<String>,
}

impl Api {
    pub fn new(base: &str, certificate_pem: &[u8]) -> anyhow::Result<Self> {
        let client = Client::builder()
            .add_root_certificate(reqwest::Certificate::from_pem(certificate_pem)?)
            .no_proxy()
            .timeout(TIMEOUT)
            .build()?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            client,
            token: None,
        })
    }

    pub fn with_token(mut self, token: String) -> Self {
        self.token = Some(token);
        self
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    pub fn get(&self, path: &str) -> anyhow::Result<Value> {
        self.json(self.builder(Method::GET, path))
    }

    pub fn post(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        self.json(self.builder(Method::POST, path).json(body))
    }

    pub fn put(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        self.json(self.builder(Method::PUT, path).json(body))
    }

    pub fn delete(&self, path: &str) -> anyhow::Result<Value> {
        self.json(self.builder(Method::DELETE, path))
    }

    /// A POST whose response may take longer than the default deadline.
    pub fn post_slow(&self, path: &str, body: &Value, timeout: Duration) -> anyhow::Result<Value> {
        self.json(self.builder(Method::POST, path).json(body).timeout(timeout))
    }

    /// The raw response body, for archives and other binary downloads.
    pub fn download(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        let response = self
            .builder(Method::GET, path)
            .timeout(Duration::from_secs(300))
            .send()?;
        let status = response.status();
        let bytes = response.bytes()?.to_vec();
        if !status.is_success() {
            bail!(
                "GET {path}: HTTP {status}: {}",
                String::from_utf8_lossy(&bytes)
            );
        }
        Ok(bytes)
    }

    pub fn upload(&self, path: &str, bytes: Vec<u8>) -> anyhow::Result<Value> {
        self.json(
            self.builder(Method::POST, path)
                .header("Content-Type", "application/octet-stream")
                .body(bytes)
                .timeout(Duration::from_secs(300)),
        )
    }

    fn builder(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.client.request(method, format!("{}{path}", self.base));
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    // Errors carry the status and body, so a scenario can assert why a request was refused.
    fn json(&self, request: RequestBuilder) -> anyhow::Result<Value> {
        let response = request.send()?;
        let status = response.status();
        let url = response.url().path().to_owned();
        let body = response.text()?;
        if !status.is_success() {
            bail!("{url}: HTTP {}: {body}", status.as_u16());
        }
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&body).with_context(|| format!("{url}: invalid JSON"))
    }
}

impl Session<'_> {
    /// The logged-in operator's client; absent only while the server restarts.
    pub fn api(&self) -> anyhow::Result<&Api> {
        self.api
            .as_ref()
            .context("the session server is not running")
    }

    pub fn get(&self, path: &str) -> anyhow::Result<Value> {
        self.api()?.get(path)
    }

    pub fn post(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        self.api()?.post(path, body)
    }

    pub fn put(&self, path: &str, body: &Value) -> anyhow::Result<Value> {
        self.api()?.put(path, body)
    }

    pub fn delete(&self, path: &str) -> anyhow::Result<Value> {
        self.api()?.delete(path)
    }
}
