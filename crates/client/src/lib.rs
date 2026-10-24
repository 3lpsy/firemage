use anyhow::Context;
mod assets;
mod service_events;
mod service_map;
mod vm;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    // Third-party defaults are Direct with system trust; API credentials and trust stay separate.
    outbound: reqwest::Client,
    base: String,
    token: Option<String>,
    request_timeout: Duration,
}
impl Client {
    /// HTTP client for third parties such as the identity provider.
    pub fn outbound_http(&self) -> reqwest::Client {
        self.outbound.clone()
    }

    pub async fn with_policy(
        base: &str,
        socket: Option<&Path>,
        token: Option<String>,
        ca: Option<&Path>,
        policy: &firemage_outbound::ClientPolicy,
        secrets: &dyn firemage_request_signing::SecretResolver,
    ) -> anyhow::Result<Self> {
        let mut client = Self::with_ca(base, socket, token, ca)?;
        let builder = firemage_outbound::routed_builder(policy, secrets).await?;
        client.http = finish(builder, ca, socket)?;
        client.request_timeout = policy.timeout;
        Ok(client)
    }

    pub async fn request_empty(
        &self,
        method: &str,
        path: &str,
        body: &impl Serialize,
    ) -> anyhow::Result<()> {
        let response = self
            .authenticated_request(method, path)?
            .json(body)
            .send()
            .await?;
        anyhow::ensure!(
            response.status().is_success(),
            "Firemage HTTP {}",
            response.status()
        );
        Ok(())
    }

    pub fn new(base: &str, socket: Option<&Path>, token: Option<String>) -> anyhow::Result<Self> {
        Self::with_ca(base, socket, token, None)
    }
    pub fn with_ca(
        base: &str,
        socket: Option<&Path>,
        token: Option<String>,
        ca: Option<&Path>,
    ) -> anyhow::Result<Self> {
        let url = reqwest::Url::parse(base)?;
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "invalid server URL"
        );
        let loopback = url.host_str().is_some_and(|h| {
            h == "localhost"
                || h.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.to_canonical().is_loopback())
        });
        anyhow::ensure!(
            url.scheme() == "https" || (url.scheme() == "http" && (socket.is_some() || loopback)),
            "remote server URL must use HTTPS"
        );
        let builder = || {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
        };
        Ok(Self {
            http: finish(builder(), ca, socket)?,
            outbound: finish(builder(), None, None)?,
            base: base.trim_end_matches('/').into(),
            token,
            request_timeout: Duration::from_secs(900),
        })
    }
    pub async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> anyhow::Result<T> {
        let mut request = self.authenticated_request(method, path)?;
        if let Some(body) = body {
            request = request.json(body);
        }
        response_json(request).await
    }
    pub(crate) fn authenticated_request(
        &self,
        method: &str,
        path: &str,
    ) -> anyhow::Result<reqwest::RequestBuilder> {
        let mut request = self
            .http
            .request(method.parse()?, format!("{}{path}", self.base));
        // Mount operations can wait for a rate-limited sync; their server deadline uses host limits.
        if !is_mount_operation(method, path) {
            request = request.timeout(self.request_timeout);
        }
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        Ok(request)
    }
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        self.request("GET", path, None::<&Value>).await
    }
    pub async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> anyhow::Result<T> {
        self.request("POST", path, Some(body)).await
    }
    pub async fn delete(&self, path: &str) -> anyhow::Result<Value> {
        self.request("DELETE", path, None::<&Value>).await
    }
}

fn finish(
    mut builder: reqwest::ClientBuilder,
    ca: Option<&Path>,
    socket: Option<&Path>,
) -> anyhow::Result<reqwest::Client> {
    if let Some(ca) = ca {
        builder =
            builder.add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(ca)?)?);
    }
    if let Some(socket) = socket {
        builder = builder.unix_socket(socket.to_path_buf());
    }
    Ok(builder.build()?)
}

pub(crate) async fn response_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> anyhow::Result<T> {
    let response = request.send().await.context("connecting to Firemage")?;
    let status = response.status();
    let text = response.text().await?;
    anyhow::ensure!(status.is_success(), "Firemage HTTP {status}: {text}");
    Ok(serde_json::from_str(if text.is_empty() {
        "null"
    } else {
        &text
    })?)
}

mod hardware;
mod managed_identities;
mod mount;
pub use mount::MountChannel;
mod shell;
pub use firemage_guest_protocol::{DetachReason, TerminalModes};
pub use shell::{InputSlot, MAX_INPUT_CHUNK, ShellChannel, ShellEvent, ShellInput};
mod shell_sessions;
mod websocket;

mod deadlines;
mod transfer;
use deadlines::is_mount_operation;

#[cfg(test)]
#[path = "tests/outbound_tests.rs"]
mod outbound_tests;
