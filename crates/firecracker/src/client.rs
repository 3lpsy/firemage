use anyhow::Context;
use firemage_errors::{ExpectedContext, Kind};
use serde_json::Value;
use std::{path::Path, time::Duration};

pub(crate) const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// True when a request got no HTTP answer: a failed connect or send, a timeout or a cut-off body.
pub fn is_transport_failure(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<reqwest::Error>())
}

#[derive(Clone)]
pub struct Firecracker {
    pub(crate) client: reqwest::Client,
}
impl Firecracker {
    pub fn new(socket: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .no_proxy()
                .unix_socket(socket.to_path_buf())
                .timeout(Duration::from_secs(120))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
        })
    }
    /// One API call. Inside a traced unit it is a `firecracker.request` client span; the refresh
    /// loop's state polls outside any unit start no trace of their own.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<(u16, Value)> {
        let call = self.send(method, path, body);
        if firemage_trace_context::current_identity().is_none() {
            return call.await;
        }
        let answered = async {
            let answer = call.await?;
            firemage_trace_context::note_status(answer.0);
            Ok(answer)
        };
        // The error can quote the VMM's fault message, which names host paths.
        firemage_trace_context::Unit::new(firemage_trace_context::Operation::FirecrackerRequest)
            .run_reported(answered, |_| "firecracker request failed")
            .await
    }
    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<(u16, Value)> {
        firemage_errors::ensure_valid!(
            matches!(method, "GET" | "PUT" | "PATCH"),
            "Firecracker method must be GET, PUT or PATCH"
        );
        firemage_errors::ensure_valid!(
            path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains(['?', '#', '\\'])
                && !path.split('/').any(|p| p == ".." || p == ".")
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/-_".contains(&b)),
            "invalid Firecracker API path"
        );
        let mut request = self
            .client
            .request(method.parse()?, format!("http://localhost{path}"));
        if method == "GET" {
            request = request.timeout(Duration::from_secs(3));
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let mut response = request
            .send()
            .await
            .context("Firecracker socket request failed")?;
        let status = response.status().as_u16();
        if response
            .content_length()
            .is_some_and(|size| size > MAX_RESPONSE_BYTES as u64)
        {
            return Err(firemage_errors::upstream!(
                "Firecracker response exceeds 8 MiB"
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
                return Err(firemage_errors::upstream!(
                    "Firecracker response exceeds 8 MiB"
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok((status, value))
    }
    pub async fn call(&self, method: &str, path: &str, body: Value) -> anyhow::Result<Value> {
        let (status, value) = self
            .request(
                method,
                path,
                if body.is_null() { None } else { Some(&body) },
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(firemage_errors::upstream!(
                "Firecracker HTTP {status}: {value}"
            ));
        }
        Ok(value)
    }
    /// A probe, polled by the refresh loop and launch: never a span of its own.
    pub async fn state(&self) -> anyhow::Result<String> {
        let (status, value) = self.send("GET", "/", None).await?;
        if !(200..300).contains(&status) {
            return Err(firemage_errors::upstream!(
                "Firecracker HTTP {status}: {value}"
            ));
        }
        value["state"]
            .as_str()
            .map(str::to_owned)
            .expected(Kind::Upstream, "Firecracker did not return instance state")
    }
}
