use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, net::IpAddr};

/// One recorded network fact: a coalesced flow minute, a proxied request, a tunnel session,
/// a DNS exchange, a dropped packet bucket, or a marker (boot, stop, caps, sampling).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkEvent {
    pub id: i64,
    /// Milliseconds since the epoch; flow rows carry their minute bucket start.
    pub at: i64,
    pub run: Option<String>,
    pub kind: NetworkEventKind,
    pub proto: Option<String>,
    pub src: Option<IpAddr>,
    pub src_port: Option<u16>,
    pub dst: Option<IpAddr>,
    pub dst_port: Option<u16>,
    pub host: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub status: Option<u16>,
    pub rule: Option<String>,
    pub verdict: Verdict,
    pub reason: Option<String>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub duration_ms: Option<u64>,
    /// Request headers after structural redaction; never response headers or bodies.
    pub headers: Option<BTreeMap<String, String>>,
    pub detail: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkEventKind {
    Flow,
    Http,
    Tunnel,
    Dns,
    Drop,
    Marker,
}
impl NetworkEventKind {
    pub const ALL: [Self; 6] = [
        Self::Flow,
        Self::Http,
        Self::Tunnel,
        Self::Dns,
        Self::Drop,
        Self::Marker,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flow => "flow",
            Self::Http => "http",
            Self::Tunnel => "tunnel",
            Self::Dns => "dns",
            Self::Drop => "drop",
            Self::Marker => "marker",
        }
    }
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == value)
            .ok_or_else(|| firemage_errors::invalid!("unknown event kind {value:?}"))
    }
}

/// `Proxied` is a flow that reached a Firemage proxy or tunnel listener, whose request verdicts
/// are the proxy rows. `Failed` is a proxy upstream failure, distinct from a policy denial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Allowed,
    Proxied,
    Denied,
    Failed,
    Unknown,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Proxied => "proxied",
            Self::Denied => "denied",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
    /// Lenient like `RunState::parse`: unknown text is `Unknown`.
    pub fn parse(value: &str) -> Self {
        serde_json::from_value(Value::String(value.into())).unwrap_or(Self::Unknown)
    }
    pub fn parse_strict(value: &str) -> anyhow::Result<Self> {
        serde_json::from_value(Value::String(value.into()))
            .map_err(|_| firemage_errors::invalid!("unknown verdict {value:?}"))
    }
}
