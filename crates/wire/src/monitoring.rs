use serde::{Deserialize, Serialize};

/// Per-VM network monitoring: off by default; `level` selects metadata rows only or
/// metadata plus a capped pcap ring (frame payload is truncated unless the host allows it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonitoringSpec {
    pub network: bool,
    pub level: MonitoringLevel,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MonitoringLevel {
    #[default]
    Metadata,
    Pcap,
}
impl MonitoringLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Pcap => "pcap",
        }
    }
    /// `metadata` or `pcap`; anything else is an error.
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        serde_json::from_value(serde_json::Value::String(value.into()))
            .map_err(|_| firemage_errors::invalid!("monitoring level must be metadata or pcap"))
    }
}
impl MonitoringSpec {
    pub fn is_off(&self) -> bool {
        !self.network
    }
    pub fn is_pcap(&self) -> bool {
        self.network && self.level == MonitoringLevel::Pcap
    }
}
