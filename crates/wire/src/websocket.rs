use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkProtocol {
    Http,
    WebSocket,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSocketState {
    Open,
    Closed,
    Interrupted,
    ObservationEnded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSocketTermination {
    PeerEof,
    IoError,
    IdleTimeout,
    Cancelled,
    ProcessExit,
    CaptureStopped,
    MonitoringDisabled,
    MonitoringLevelChanged,
}

/// Safe connection metadata; message content and negotiated tokens are never recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebSocketSession {
    pub session_id: String,
    pub state: WebSocketState,
    pub revision: u64,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<WebSocketTermination>,
}

impl WebSocketSession {
    pub fn is_terminal(&self) -> bool {
        self.state != WebSocketState::Open
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_asset_id(&self.session_id)?;
        firemage_errors::ensure_valid!(
            self.revision > 0
                && self.revision <= i64::MAX as u64
                && self.started_at_ms >= 0
                && self.updated_at_ms >= self.started_at_ms,
            "invalid WebSocket session revision or time"
        );
        firemage_errors::ensure_valid!(
            self.is_terminal() == self.termination.is_some(),
            "WebSocket termination must match session state"
        );
        Ok(())
    }

    pub fn from_detail(detail: Option<&serde_json::Value>) -> anyhow::Result<Option<Self>> {
        let Some(value) = detail.and_then(|value| value.get("websocket")) else {
            return Ok(None);
        };
        firemage_errors::ensure_valid!(
            detail
                .and_then(|value| value.get("protocol"))
                .and_then(|value| value.as_str())
                == Some("websocket"),
            "WebSocket session requires protocol marker"
        );
        let session: Self = serde_json::from_value(value.clone())?;
        session.validate()?;
        Ok(Some(session))
    }
}
