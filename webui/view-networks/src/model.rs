use crate::gateway::Gateway;
use firemage_webui_provider_api::text;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq)]
pub enum Families {
    Ipv4,
    Ipv6,
    Dual,
}
impl Families {
    pub fn is_ipv4(self) -> bool {
        matches!(self, Self::Ipv4 | Self::Dual)
    }
    pub fn is_ipv6(self) -> bool {
        matches!(self, Self::Ipv6 | Self::Dual)
    }
}

#[derive(Clone)]
pub struct Draft {
    pub name: String,
    pub families: Families,
    pub subnet: String,
    pub gateway: Gateway,
    pub subnet6: String,
    pub gateway6: Gateway,
    pub policy: String,
    pub address: String,
    pub address6: String,
}
impl Draft {
    pub fn new(initial: &Value) -> Self {
        let subnet = initial["subnet"].as_str().unwrap_or("172.30.0.0/24");
        let subnet6 = initial["subnet6"].as_str().unwrap_or("fd30::/64");
        Self {
            name: text(initial, "name"),
            families: match (
                initial["subnet"].is_string(),
                initial["subnet6"].is_string(),
            ) {
                (true, true) => Families::Dual,
                (false, true) => Families::Ipv6,
                _ => Families::Ipv4,
            },
            subnet: subnet.into(),
            gateway: Gateway::new(initial["gateway"].as_str(), subnet),
            subnet6: subnet6.into(),
            gateway6: Gateway::new(initial["gateway6"].as_str(), subnet6),
            policy: initial["policy"]["mode"]
                .as_str()
                .unwrap_or("isolated")
                .into(),
            address: text(&initial["policy"], "address"),
            address6: text(&initial["policy"], "address6"),
        }
    }

    /// The validated spec; `previous` is the stored name an edit may keep.
    pub fn value(&self, previous: Option<&str>) -> Result<Value, String> {
        firemage_wire::ensure_alias_change("network name", &self.name, previous)
            .map_err(|error| error.to_string())?;
        let mut value = json!({"name": self.name, "policy": {"mode": self.policy}});
        if self.families.is_ipv4() {
            value["subnet"] = json!(self.subnet);
            value["gateway"] = json!(self.gateway.value);
            if self.policy == "host-only" && !self.address.trim().is_empty() {
                value["policy"]["address"] = json!(self.address);
            }
        }
        if self.families.is_ipv6() {
            value["subnet6"] = json!(self.subnet6);
            value["gateway6"] = json!(self.gateway6.value);
            if self.policy == "host-only" && !self.address6.trim().is_empty() {
                value["policy"]["address6"] = json!(self.address6);
            }
        }
        let spec: firemage_wire::NetworkSpec =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        spec.validate().map_err(|error| error.to_string())?;
        serde_json::to_value(spec).map_err(|error| error.to_string())
    }
}

/// "3 VMs" under a network's name; absent when the server sent no count.
pub fn vm_count(network: &Value) -> Option<String> {
    let count = network["vm_count"].as_u64()?;
    Some(format!("{count} VM{}", if count == 1 { "" } else { "s" }))
}

/// A traffic row's sub-line: a Job's latest run and state, and a note when monitoring is off.
pub fn traffic_detail(vm: &Value) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(number) = vm["run"]["number"].as_u64() {
        parts.push(format!("run #{number}, {}", text(&vm["run"], "state")));
    }
    if vm["monitoring"].is_null() {
        parts.push("monitoring off".to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}
