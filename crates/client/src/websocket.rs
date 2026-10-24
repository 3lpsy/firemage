use anyhow::Context;
use reqwest::header::HeaderMap;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
    },
};

/// Both mount and shell channels carry at most 64 KiB per message.
const MAX_MESSAGE_BYTES: usize = 65_536;

impl super::Client {
    /// Bearer-authenticated WebSocket upgrade over this client's transport (TCP or Unix socket).
    /// The server must accept `protocols[0]`; a refusal reports the server's status and reason.
    pub(crate) async fn websocket(
        &self,
        path: &str,
        protocols: &[&str],
    ) -> anyhow::Result<(WebSocketStream<reqwest::Upgraded>, HeaderMap)> {
        let key = generate_key();
        let response = self
            .authenticated_request("GET", path)?
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", &key)
            .header("sec-websocket-protocol", protocols.join(", "))
            .send()
            .await
            .context("connecting to Firemage")?;
        let status = response.status();
        if status != reqwest::StatusCode::SWITCHING_PROTOCOLS {
            let text = response.text().await.unwrap_or_default();
            anyhow::bail!(
                "Firemage HTTP {status}: {}",
                text.chars().take(512).collect::<String>()
            );
        }
        let expected = derive_accept_key(key.as_bytes());
        let headers = response.headers().clone();
        anyhow::ensure!(
            headers
                .get("sec-websocket-accept")
                .is_some_and(|value| value == expected.as_str())
                && headers
                    .get("sec-websocket-protocol")
                    .is_some_and(
                        |value| Some(value.as_bytes()) == protocols.first().map(|p| p.as_bytes())
                    ),
            "invalid websocket handshake"
        );
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let socket =
            WebSocketStream::from_raw_socket(response.upgrade().await?, Role::Client, Some(config))
                .await;
        Ok((socket, headers))
    }
}
