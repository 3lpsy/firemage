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
            .ok_or_else(|| anyhow::anyhow!("unknown event kind {value:?}"))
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
            .map_err(|_| anyhow::anyhow!("unknown verdict {value:?}"))
    }
}

pub const NETWORK_EVENT_DEFAULT_LIMIT: u32 = 200;
pub const NETWORK_EVENT_MAX_LIMIT: u32 = 1000;

/// Query-string filter of the event list; `kind` is a comma list, `before` a keyset cursor on id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkEventFilter {
    pub protocol: Option<crate::NetworkProtocol>,
    pub run: Option<String>,
    pub kind: Option<String>,
    pub verdict: Option<Verdict>,
    /// Host, address, path or rule substring, at most 256 characters.
    pub q: Option<String>,
    pub port: Option<u16>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub before: Option<i64>,
    pub limit: Option<u32>,
}
impl NetworkEventFilter {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(run) = &self.run {
            crate::ensure_asset_id(run)?;
        }
        self.kinds()?;
        if let Some(q) = &self.q {
            anyhow::ensure!(
                q.len() <= 256 && !q.contains('\0'),
                "filter text must be at most 256 characters"
            );
        }
        anyhow::ensure!(
            self.limit
                .is_none_or(|limit| (1..=NETWORK_EVENT_MAX_LIMIT).contains(&limit)),
            "limit must be 1-{NETWORK_EVENT_MAX_LIMIT}"
        );
        anyhow::ensure!(
            self.since.is_none_or(|v| v >= 0)
                && self.until.is_none_or(|v| v >= 0)
                && self.before.is_none_or(|v| v >= 0),
            "time and cursor values must be non-negative"
        );
        Ok(())
    }
    /// The parsed `kind` list; empty means every kind.
    pub fn kinds(&self) -> anyhow::Result<Vec<NetworkEventKind>> {
        let Some(kinds) = self.kind.as_deref().filter(|k| !k.is_empty()) else {
            return Ok(Vec::new());
        };
        kinds.split(',').map(NetworkEventKind::parse).collect()
    }
    pub fn limit(&self) -> u32 {
        self.limit
            .unwrap_or(NETWORK_EVENT_DEFAULT_LIMIT)
            .clamp(1, NETWORK_EVENT_MAX_LIMIT)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkEventList {
    pub events: Vec<NetworkEvent>,
    /// Cursor for the next page (`before=`), absent on the last page.
    pub next_before: Option<i64>,
    pub total: u64,
    #[serde(default)]
    pub resource_total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleCounter {
    pub label: String,
    pub packets: u64,
    pub bytes: u64,
}

/// Totals for one VM (or one run); live session counters are merged in while capturing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkSummary {
    pub enabled: bool,
    pub level: Option<MonitoringLevelView>,
    pub active: bool,
    pub rows: u64,
    pub row_cap: u64,
    pub pcap_bytes: u64,
    pub pcap_cap: u64,
    pub allowed_bytes: u64,
    pub denied_packets: u64,
    pub denied_bytes: u64,
    pub by_kind: BTreeMap<String, u64>,
    pub by_verdict: BTreeMap<String, u64>,
    pub rule_counters: Vec<RuleCounter>,
    pub top_hosts: Vec<(String, u64)>,
    pub markers: u64,
    pub first_at: Option<i64>,
    pub last_at: Option<i64>,
    /// Network policy mode (`isolated`, `host-only`, ...); the empty-state copy keys on it.
    pub policy: String,
    pub detail: Option<Value>,
}
pub type MonitoringLevelView = crate::MonitoringLevel;

/// Per-network aggregate over a time window for the VMs the caller may see.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkTraffic {
    pub network: String,
    pub since: i64,
    pub until: i64,
    pub vms: Vec<VmTraffic>,
    pub top_destinations: Vec<(String, u64)>,
    pub denied: u64,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VmTraffic {
    pub id: String,
    pub name: String,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub denied: u64,
    pub rows: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkClear {
    pub run: Option<String>,
}
impl NetworkClear {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(run) = &self.run {
            crate::ensure_asset_id(run)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkClearResult {
    pub deleted: u64,
    pub pcap_removed: bool,
}

#[cfg(test)]
#[path = "tests/network_event_tests.rs"]
mod tests;
