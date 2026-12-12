pub use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
            firemage_errors::ensure_valid!(
                q.len() <= 256 && !q.contains('\0'),
                "filter text must be at most 256 characters"
            );
        }
        firemage_errors::ensure_valid!(
            self.limit
                .is_none_or(|limit| (1..=NETWORK_EVENT_MAX_LIMIT).contains(&limit)),
            "limit must be 1-{NETWORK_EVENT_MAX_LIMIT}"
        );
        firemage_errors::ensure_valid!(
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
    /// A Job's latest run; absent for a Persistent VM or a Job that has not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<TrafficRun>,
    /// Monitoring level of that run, or of a Persistent VM; absent while monitoring is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<crate::MonitoringLevel>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrafficRun {
    pub number: u32,
    pub state: crate::RunState,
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
mod tests;
