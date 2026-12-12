use crate::tabs::Tab;
use serde_json::{Value, json};

/// Dialog state as typed; `build` turns it into the overrides object with only changed sections.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub command: String,
    pub environment: Vec<(String, Value)>,
    pub userdata: String,
    pub metadata: String,
    pub vcpus: String,
    pub memory: String,
    /// `off`, `metadata`, `pcap`, or `inherit` for the VM setting.
    pub monitoring: String,
}

/// Draft value meaning "keep the VM's monitoring setting".
pub const INHERIT: &str = "inherit";

/// Display label of a monitoring level.
pub fn level_label(level: &str) -> &'static str {
    match level {
        "metadata" => "Metadata",
        "pcap" => "Metadata + pcap",
        _ => "Off",
    }
}

/// What the VM already defines; a section equal to its baseline is not sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Baseline {
    pub command: String,
    pub userdata: String,
    pub metadata: String,
    pub vcpus: String,
    pub memory: String,
    /// `off`, `metadata` or `pcap`.
    pub monitoring: String,
}

impl Baseline {
    pub fn of(spec: &Value) -> Self {
        let json = |value: &Value| {
            if value.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(value).unwrap_or_default()
            }
        };
        Self {
            command: json(&spec["workload"]["command"]),
            userdata: spec["userdata"].as_str().unwrap_or_default().to_owned(),
            metadata: json(&spec["metadata"]),
            vcpus: spec["vcpus"].as_u64().unwrap_or(1).to_string(),
            memory: spec["memory_mib"].as_u64().unwrap_or(256).to_string(),
            monitoring: if spec["monitoring"]["network"].as_bool().unwrap_or(false) {
                spec["monitoring"]["level"]
                    .as_str()
                    .unwrap_or("metadata")
                    .to_owned()
            } else {
                "off".into()
            },
        }
    }
    #[cfg(test)]
    pub fn draft(&self) -> Draft {
        Draft {
            command: self.command.clone(),
            environment: Vec::new(),
            userdata: self.userdata.clone(),
            metadata: self.metadata.clone(),
            vcpus: self.vcpus.clone(),
            memory: self.memory.clone(),
            monitoring: INHERIT.into(),
        }
    }
}

/// Validation failure naming the tab that holds the rejected field.
pub type Rejected = (Tab, String);

fn reject(tab: Tab, message: impl ToString) -> Rejected {
    (tab, message.to_string())
}

impl Draft {
    /// `Ok(None)` when nothing differs from the VM definition; an error names the tab at fault.
    pub fn build(&self, baseline: &Baseline) -> Result<Option<Value>, Rejected> {
        let mut overrides = serde_json::Map::new();
        if self.command.trim() != baseline.command.trim() {
            let command: Vec<String> = if self.command.trim().is_empty() {
                return Err(reject(
                    Tab::Command,
                    "Command override must be a JSON array of arguments; leave the image command by keeping the original value.",
                ));
            } else {
                serde_json::from_str(&self.command).map_err(|_| {
                    reject(
                        Tab::Command,
                        "Command override must be a JSON array of arguments.",
                    )
                })?
            };
            firemage_wire::ensure_command(&command).map_err(|error| reject(Tab::Command, error))?;
            overrides.insert("command".into(), json!(command));
        }
        if !self.environment.is_empty() {
            let mut values = serde_json::Map::new();
            for (name, value) in &self.environment {
                if name.trim().is_empty() {
                    return Err(reject(
                        Tab::Environment,
                        "Every environment override needs a name.",
                    ));
                }
                if values
                    .insert(name.trim().to_owned(), value.clone())
                    .is_some()
                {
                    return Err(reject(
                        Tab::Environment,
                        format!("Environment override {} is listed twice.", name.trim()),
                    ));
                }
            }
            let parsed: std::collections::BTreeMap<String, firemage_wire::EnvironmentValue> =
                serde_json::from_value(Value::Object(values.clone()))
                    .map_err(|_| reject(Tab::Environment, "Environment overrides are invalid."))?;
            firemage_wire::validate_environment(&parsed)
                .map_err(|error| reject(Tab::Environment, error))?;
            overrides.insert("environment".into(), Value::Object(values));
        }
        if self.userdata != baseline.userdata {
            overrides.insert("userdata".into(), json!(self.userdata));
        }
        if self.metadata.trim() != baseline.metadata.trim() {
            let metadata: Value = serde_json::from_str(&self.metadata)
                .map_err(|_| reject(Tab::Metadata, "Metadata override must be valid JSON."))?;
            overrides.insert("metadata".into(), metadata);
        }
        if self.vcpus.trim() != baseline.vcpus {
            let vcpus: u8 = self
                .vcpus
                .trim()
                .parse()
                .ok()
                .filter(|v| (1..=32).contains(v))
                .ok_or(reject(Tab::Resources, "Use 1–32 vCPUs."))?;
            overrides.insert("vcpus".into(), json!(vcpus));
        }
        if self.memory.trim() != baseline.memory {
            let memory: u32 = self
                .memory
                .trim()
                .parse()
                .ok()
                .filter(|m| (64..=1_048_576).contains(m))
                .ok_or(reject(Tab::Resources, "Use 64–1048576 MiB memory."))?;
            overrides.insert("memory_mib".into(), json!(memory));
        }
        if self.monitoring != INHERIT && self.monitoring != baseline.monitoring {
            let monitoring = match self.monitoring.as_str() {
                "off" => json!({"network": false}),
                level @ ("metadata" | "pcap") => json!({"network": true, "level": level}),
                _ => return Err(reject(Tab::Network, "Choose a monitoring level.")),
            };
            overrides.insert("monitoring".into(), monitoring);
        }
        Ok((!overrides.is_empty()).then_some(Value::Object(overrides)))
    }
}

#[cfg(test)]
mod tests;
