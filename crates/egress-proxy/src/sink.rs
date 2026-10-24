use firemage_wire::Verdict;
use std::collections::BTreeMap;

/// Receives proxy and tunnel outcomes; one sink per manager, attributed by VM id.
pub trait EgressSink: Send + Sync {
    fn emit(&self, event: ProxyEvent);
    /// Binds accepted sessions to their opening capture; ordinary outcomes use `emit`.
    fn websocket(&self, _: ProxyEvent) -> std::sync::Arc<dyn WebSocketSink> {
        std::sync::Arc::new(NoopSink)
    }
}
/// Cumulative snapshots of one session, with a final terminal update before drain.
pub trait WebSocketSink: Send + Sync {
    fn update(&self, event: ProxyEvent);
}
impl WebSocketSink for NoopSink {
    fn update(&self, _: ProxyEvent) {}
}

/// Default sink of `EgressManager::new`: drops everything.
pub struct NoopSink;
impl EgressSink for NoopSink {
    fn emit(&self, _: ProxyEvent) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyKind {
    Socks {
        transport: firemage_egress_policy::SocksTransport,
    },
    Http,
    Connect,
    Tunnel {
        name: String,
        target: (String, u16),
    },
    UnixTunnel {
        name: String,
        grant: String,
    },
}

/// Headers after structural redaction; bodies are never captured.
pub type Redacted = BTreeMap<String, String>;

#[derive(Debug, Clone)]
pub struct ProxyEvent {
    pub guest: Option<std::net::IpAddr>,
    pub vm: String,
    pub at_ms: i64,
    pub kind: ProxyKind,
    pub verdict: Verdict,
    pub reason: Option<String>,
    pub scheme: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub method: Option<String>,
    /// URL path plus query parameter names only (`/v1/items?limit&token`).
    pub path: Option<String>,
    pub rule: Option<String>,
    pub status: Option<u16>,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub duration_ms: u64,
    pub headers: Option<Redacted>,
    pub detail: Option<serde_json::Value>,
}
impl ProxyEvent {
    pub fn new(vm: &str, kind: ProxyKind, verdict: Verdict) -> Self {
        Self {
            guest: None,
            vm: vm.to_owned(),
            at_ms: now_ms(),
            kind,
            verdict,
            reason: None,
            scheme: None,
            host: None,
            port: None,
            method: None,
            path: None,
            rule: None,
            status: None,
            bytes_in: 0,
            bytes_out: 0,
            duration_ms: 0,
            headers: None,
            detail: None,
        }
    }
}
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
