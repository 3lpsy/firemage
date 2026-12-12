use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceEventFilter {
    pub vm: Option<String>,
    pub run: Option<String>,
    pub route: Option<String>,
    pub protocol: Option<String>,
    pub state: Option<String>,
    pub before: Option<i64>,
    pub limit: Option<u32>,
}
impl ServiceEventFilter {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        for id in [&self.vm, &self.run, &self.route].into_iter().flatten() {
            crate::ensure_asset_id(id)?;
        }
        firemage_errors::ensure_valid!(
            self.limit.is_none_or(|v| v > 0 && v <= 500),
            "service event limit must be 1..500"
        );
        firemage_errors::ensure_valid!(
            self.before.is_none_or(|v| v > 0),
            "invalid service event cursor"
        );
        if let Some(protocol) = &self.protocol {
            firemage_errors::ensure_valid!(
                ["tcp", "udp", "tls", "http", "websocket"].contains(&protocol.as_str()),
                "invalid service protocol"
            );
        }
        if let Some(state) = &self.state {
            firemage_errors::ensure_valid!(
                ["open", "closed", "interrupted"].contains(&state.as_str()),
                "invalid service state"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceEvent {
    pub id: i64,
    pub service_map_id: String,
    pub route_id: Option<String>,
    pub vm_id: Option<String>,
    pub run_id: Option<String>,
    pub connection_id: String,
    pub generation: u64,
    pub protocol: String,
    pub state: String,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub client_address: Option<String>,
    pub hostname: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub status: Option<u16>,
    pub termination: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ServiceEventPage {
    pub events: Vec<ServiceEvent>,
    pub next_cursor: Option<i64>,
    #[serde(default)]
    pub resource_total: u64,
}
