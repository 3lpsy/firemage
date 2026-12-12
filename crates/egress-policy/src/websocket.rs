use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const WEBSOCKET_IDLE_TIMEOUT_SECS: std::ops::RangeInclusive<u32> = 10..=86400;
pub const DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS: u32 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSocketOptions {
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout_secs: u32,
}

fn default_idle_timeout() -> u32 {
    DEFAULT_WEBSOCKET_IDLE_TIMEOUT_SECS
}
impl Default for WebSocketOptions {
    fn default() -> Self {
        Self {
            idle_timeout_secs: default_idle_timeout(),
        }
    }
}
impl crate::HttpRule {
    pub(crate) fn ensure_websocket(&self) -> Result<()> {
        let Some(options) = &self.websocket else {
            return Ok(());
        };
        firemage_errors::ensure_valid!(
            self.action.is_allow(),
            "deny rules cannot enable WebSockets"
        );
        firemage_errors::ensure_valid!(
            self.methods.is_empty() || self.methods.iter().any(|m| crate::is_glob_match(m, "GET")),
            "WebSocket rules must allow GET"
        );
        firemage_errors::ensure_valid!(
            WEBSOCKET_IDLE_TIMEOUT_SECS.contains(&options.idle_timeout_secs),
            "WebSocket idle timeout must be between 10 and 86400 seconds"
        );
        let written = firemage_request_signing::written_headers(self.signing.as_ref());
        for name in self
            .headers
            .keys()
            .map(String::as_str)
            .chain(written.iter().map(|h| h.as_str()))
        {
            let name = name.to_ascii_lowercase();
            firemage_errors::ensure_valid!(
                !name.starts_with("sec-websocket-")
                    && !matches!(
                        name.as_str(),
                        "connection"
                            | "upgrade"
                            | "host"
                            | "origin"
                            | "content-length"
                            | "transfer-encoding"
                    ),
                "WebSocket rules cannot replace handshake or framing headers"
            );
        }
        Ok(())
    }
}
