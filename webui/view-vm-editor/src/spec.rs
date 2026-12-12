use serde_json::{Value, json};
#[derive(Clone, PartialEq)]
pub struct Form {
    pub name: String,
    pub description: String,
    pub mode: String,
    pub isolation: String,
    pub socket: String,
    pub kernel: String,
    pub source: String,
    pub rootfs: String,
    pub connection: Option<firemage_wire::OutboundConnection>,
    pub rootfs_sha: String,
    pub rootfs_size: String,
    pub kind: String,
    pub keep_latest: String,
    pub command: String,
    pub terminal: bool,
    pub web_terminal: bool,
    pub shell_command: String,
    pub shell_sessions: firemage_webui_component_web_shell::TerminalForm,
    pub metadata: String,
    pub registry: crate::registry::RegistryForm,
    pub vcpus: String,
    pub memory: String,
    pub network: String,
    pub address: String,
    pub address6: String,
    pub mac: String,
    pub monitoring: String,
    pub userdata: String,
    pub userdata_asset: String,
    pub userdata_asset_refresh: firemage_wire::AssetRefreshPolicy,
    pub userdata_from_asset: bool,
    pub boot_args: String,
}
impl Form {
    pub fn spec(self) -> Result<Value, String> {
        self.build(false)
    }
    pub fn draft(self) -> Result<Value, String> {
        self.build(true)
    }
    fn build(self, is_draft: bool) -> Result<Value, String> {
        let vcpus = self.vcpus.parse::<u8>();
        let memory = self.memory.parse::<u32>();
        if !is_draft
            && (!vcpus.as_ref().is_ok_and(|v| (1..=32).contains(v))
                || !memory.as_ref().is_ok_and(|m| *m >= 64))
        {
            return Err("Use 1–32 vCPUs and at least 64 MiB memory".into());
        }
        let vcpus = vcpus.map_or_else(|_| json!(self.vcpus), |v| json!(v));
        let memory = memory.map_or_else(|_| json!(self.memory), |v| json!(v));
        let mut spec = json!(
            { "name" : self.name, "vcpus" : vcpus, "memory_mib" : memory, "boot_args" :
            self.boot_args, "files" : [], "drives" : [] }
        );
        let description = self.description.trim();
        if description.chars().count() > firemage_wire::MAX_DESCRIPTION_CHARS && !is_draft {
            return Err(format!(
                "Keep the description to {} characters.",
                firemage_wire::MAX_DESCRIPTION_CHARS
            ));
        }
        if !description.is_empty() {
            spec["description"] = json!(description);
        }
        let isolation = if self.mode == "socket" {
            "external"
        } else {
            self.isolation.as_str()
        };
        if !matches!(isolation, "jailed" | "trusted" | "external")
            || self.mode != "socket" && isolation == "external"
        {
            return Err("Choose a valid host isolation mode.".into());
        }
        spec["security"] = json!({"mode": isolation});
        if !matches!(self.kind.as_str(), "" | "persistent" | "job") {
            return Err("Choose Persistent or Job.".into());
        }
        spec["kind"] = json!(effective_kind(&self.kind, &self.source, &self.mode));
        let keep = self.keep_latest.trim();
        if spec["kind"] == "job" && !keep.is_empty() {
            spec["keep_latest"] = match keep.parse::<u32>() {
                Ok(n) if (1..=firemage_wire::MAX_KEEP_LATEST).contains(&n) => json!(n),
                _ if is_draft => json!(keep),
                _ => {
                    return Err(format!(
                        "Keep latest runs must be 1–{}, or blank to keep every run.",
                        firemage_wire::MAX_KEEP_LATEST
                    ));
                }
            };
        }
        spec["terminal"] = json!(self.terminal);
        if self.web_terminal {
            if self.mode == "socket" {
                return Err("Web Terminal requires a managed VM.".into());
            }
            let command = if self.shell_command.trim().is_empty() {
                json!(["/bin/sh", "-i"])
            } else {
                parse_json(&self.shell_command, "Shell command", is_draft)?
            };
            let mut terminal = json!({"command":command});
            self.shell_sessions.apply(&mut terminal, is_draft)?;
            if !is_draft {
                // The session count is checked by the server against the saved `max_sessions`.
                let mut check = terminal.clone();
                check["max_sessions"] = json!(32);
                let check: firemage_wire::WebTerminal = serde_json::from_value(check)
                    .map_err(|_| "Shell command must be a JSON array of arguments.".to_owned())?;
                check.validate().map_err(|error| error.to_string())?;
            }
            spec["web_terminal"] = terminal;
        }
        if !self.metadata.trim().is_empty() {
            spec["metadata"] = parse_json(&self.metadata, "Metadata", is_draft)?;
        }
        if self.mode == "socket" {
            spec["socket"] = json!(self.socket);
        } else {
            if !is_draft && (self.kernel.is_empty() || self.rootfs.is_empty()) {
                return Err("Kernel and root disk are required".into());
            }
            if !is_draft && (self.kernel.contains('/') || self.kernel.contains('\\')) {
                return Err("Choose a kernel from the kernel library.".into());
            }
            spec["kernel"] = json!({"kind":"kernel", "name":self.kernel});
            spec["rootfs"] = match self.source.as_str() {
                "remote" => {
                    json!(
                        { "kind" : "remote", "url" : self.rootfs, "sha256" : self
                        .rootfs_sha }
                    )
                }
                "oci" => {
                    if !is_draft {
                        ensure_oci_reference(&self.rootfs)?;
                    }
                    let size = self.rootfs_size.parse::<u64>();
                    if !is_draft
                        && !size
                            .as_ref()
                            .is_ok_and(|n| (16..=firemage_wire::MAX_OCI_DISK_MIB).contains(n))
                    {
                        return Err("Root disk size must be 16-65536 MiB.".into());
                    }
                    let size = size.map_or_else(|_| json!(self.rootfs_size), |n| json!(n));
                    let mut rootfs = json!({"kind":"oci", "image":self.rootfs, "size_mib":size});
                    if !self.command.trim().is_empty() {
                        let command = parse_json(&self.command, "Workload command", is_draft)?;
                        if !is_draft {
                            let workload: firemage_wire::Workload = serde_json::from_value(
                                json!({"command":command}),
                            )
                            .map_err(|_| {
                                "Workload command must be a JSON array of arguments.".to_owned()
                            })?;
                            workload.validate().map_err(|e| e.to_string())?;
                        }
                        spec["workload"] = json!({"command":command});
                    }
                    if let Some(registry) = self.registry.value()? {
                        rootfs["registry"] = registry;
                    }
                    rootfs
                }
                _ => json!({ "kind" : "local", "path" : self.rootfs }),
            };
        }
        if matches!(self.source.as_str(), "remote" | "oci")
            && self.mode != "socket"
            && let Some(connection) = self.connection
        {
            connection.validate().map_err(|error| error.to_string())?;
            spec["rootfs"]["connection"] = json!(connection);
        }
        if !self.network.is_empty() {
            spec["network"] = json!({"network": self.network});
            if !self.mac.trim().is_empty() {
                spec["network"]["mac"] = json!(self.mac.trim());
            }
            if !self.address.trim().is_empty() {
                spec["network"]["address"] = json!(self.address);
            }
            if !self.address6.trim().is_empty() {
                spec["network"]["address6"] = json!(self.address6);
            }
            if !matches!(self.monitoring.as_str(), "" | "off" | "metadata" | "pcap") {
                return Err("Choose a monitoring level.".into());
            }
            if matches!(self.monitoring.as_str(), "metadata" | "pcap") {
                spec["monitoring"] = json!({"network": true, "level": self.monitoring});
            }
        }
        firemage_webui_component_boot::apply_userdata(
            &mut spec,
            self.userdata_from_asset,
            &self.userdata,
            &self.userdata_asset,
            is_draft,
        )?;
        if self.userdata_from_asset {
            spec["userdata_asset_refresh"] = json!(self.userdata_asset_refresh);
        }
        Ok(spec)
    }
}

/// An explicit type wins; otherwise a managed OCI image is a Job and anything else Persistent.
pub fn effective_kind(kind: &str, source: &str, mode: &str) -> &'static str {
    match kind {
        "job" => "job",
        "persistent" => "persistent",
        _ if source == "oci" && mode != "socket" => "job",
        _ => "persistent",
    }
}

fn ensure_oci_reference(image: &str) -> Result<(), String> {
    firemage_wire::Asset::Oci {
        image: image.into(),
        size_mib: 2048,
        registry: None,
        connection: None,
    }
    .validate()
    .map_err(|error| error.to_string())
}
/// TOML has no null; omitted optional fields preserve the VM wire defaults.
pub fn to_toml(value: &Value) -> Result<String, String> {
    if let Some(metadata) = value.get("metadata").filter(|metadata| !metadata.is_null()) {
        toml::Value::try_from(metadata).map_err(|_| {
            "Metadata contains values TOML cannot represent, such as JSON null. Keep using Guided setup to preserve them."
                .to_owned()
        })?;
    }
    fn clean(value: &Value) -> Value {
        match value {
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), clean(v)))
                    .collect(),
            ),
            Value::Array(values) => Value::Array(values.iter().map(clean).collect()),
            other => other.clone(),
        }
    }
    toml::to_string_pretty(&clean(value)).map_err(|e| e.to_string())
}

fn parse_json(text: &str, label: &str, is_draft: bool) -> Result<Value, String> {
    match serde_json::from_str(text) {
        Ok(value) => Ok(value),
        Err(_) if is_draft => Ok(json!(text)),
        Err(error) => Err(format!("{label} is invalid JSON: {error}")),
    }
}
