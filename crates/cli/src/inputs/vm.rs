use clap::Args;
use firemage_wire::VmConfigDocument;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// `--file SPEC.toml`, or the fields of a portable VM document as flags.
#[derive(Args, Clone, Default)]
pub struct VmArgs {
    /// A raw VM spec TOML file (ids, not aliases) instead of the field flags.
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub name: Option<String>,
    /// job or persistent.
    #[arg(long, value_parser = ["job", "persistent"])]
    pub kind: Option<String>,
    /// OCI image reference for the root disk.
    #[arg(long)]
    pub image: Option<String>,
    /// Root disk size for an OCI image.
    #[arg(long)]
    pub size_mib: Option<u64>,
    /// Kernel alias from the catalog.
    #[arg(long)]
    pub kernel: Option<String>,
    /// Egress policy alias.
    #[arg(long)]
    pub egress_policy: Option<String>,
    /// Network name; needs --address and --mac.
    #[arg(long, requires_all = ["address", "mac"])]
    pub network: Option<String>,
    #[arg(long)]
    pub address: Option<std::net::Ipv4Addr>,
    #[arg(long)]
    pub mac: Option<String>,
    /// Asset attachment ALIAS:/guest/path[:MODE] (octal MODE, default 644).
    #[arg(long = "attach")]
    pub attachments: Vec<String>,
    /// Network monitoring: off, metadata or pcap.
    #[arg(long, value_parser = ["off", "metadata", "pcap"])]
    pub monitor: Option<String>,
    #[arg(long)]
    pub vcpus: Option<u8>,
    /// Memory in MiB.
    #[arg(long)]
    pub memory: Option<u32>,
    /// Workload command as a JSON array of arguments.
    #[arg(long)]
    pub command: Option<String>,
    /// Userdata shell script file, run before the workload.
    #[arg(long)]
    pub userdata: Option<PathBuf>,
    /// Environment entry KEY=VALUE.
    #[arg(long = "env")]
    pub environment: Vec<String>,
    /// jailed (default) or trusted.
    #[arg(long, value_parser = ["jailed", "trusted"])]
    pub security: Option<String>,
}

impl VmArgs {
    /// Whether any field flag was given; `--file` and the field flags are alternatives.
    pub fn is_by_fields(&self) -> bool {
        let VmArgs {
            file: _,
            name,
            kind,
            image,
            size_mib,
            kernel,
            egress_policy,
            network,
            address,
            mac,
            attachments,
            monitor,
            vcpus,
            memory,
            command,
            userdata,
            environment,
            security,
        } = self;
        name.is_some()
            || kind.is_some()
            || image.is_some()
            || size_mib.is_some()
            || kernel.is_some()
            || egress_policy.is_some()
            || network.is_some()
            || address.is_some()
            || mac.is_some()
            || !attachments.is_empty()
            || monitor.is_some()
            || vcpus.is_some()
            || memory.is_some()
            || command.is_some()
            || userdata.is_some()
            || !environment.is_empty()
            || security.is_some()
    }
    /// The document as TOML text, which both backends import with alias resolution.
    pub fn document(self) -> anyhow::Result<String> {
        super::ensure_exclusive(self.file.is_some(), self.is_by_fields(), "vm")?;
        if let Some(file) = self.file {
            return Ok(std::fs::read_to_string(file)?);
        }
        let mut vm = Map::new();
        let name = self
            .name
            .ok_or_else(|| anyhow::anyhow!("--name is required"))?;
        vm.insert("name".into(), json!(name));
        vm.insert("kind".into(), json!(self.kind.as_deref().unwrap_or("job")));
        if let Some(image) = self.image {
            let mut rootfs = json!({"kind": "oci", "image": image});
            if let Some(size) = self.size_mib {
                rootfs["size_mib"] = json!(size);
            }
            vm.insert("rootfs".into(), rootfs);
        }
        if let Some(network) = self.network {
            vm.insert(
                "network".into(),
                json!({"network": network, "address": self.address, "mac": self.mac}),
            );
        }
        if let Some(monitor) = self.monitor.filter(|m| m != "off") {
            vm.insert(
                "monitoring".into(),
                json!({"network": true, "level": monitor}),
            );
        }
        if let Some(vcpus) = self.vcpus {
            vm.insert("vcpus".into(), json!(vcpus));
        }
        if let Some(memory) = self.memory {
            vm.insert("memory_mib".into(), json!(memory));
        }
        if let Some(command) = self.command {
            let command: Vec<String> = serde_json::from_str(&command)
                .map_err(|_| anyhow::anyhow!("--command must be a JSON array of strings"))?;
            vm.insert("workload".into(), json!({"command": command}));
        }
        if let Some(userdata) = self.userdata {
            vm.insert("userdata".into(), json!(std::fs::read_to_string(userdata)?));
        }
        if !self.environment.is_empty() {
            let mut environment = Map::new();
            for entry in &self.environment {
                let (key, value) = crate::overrides::split(entry)?;
                environment.insert(key.into(), json!(value));
            }
            vm.insert("environment".into(), Value::Object(environment));
        }
        if let Some(security) = self.security {
            vm.insert("security".into(), json!({"mode": security}));
        }
        let mut attachments = Vec::new();
        for attach in &self.attachments {
            let mut parts = attach.splitn(3, ':');
            let (alias, destination) = (parts.next().unwrap_or_default(), parts.next());
            let destination = destination
                .filter(|d| d.starts_with('/'))
                .ok_or_else(|| anyhow::anyhow!("--attach needs ALIAS:/guest/path[:MODE]"))?;
            let mode = match parts.next() {
                Some(mode) => u32::from_str_radix(mode, 8)?,
                None => 0o644,
            };
            attachments.push(json!({"alias": alias, "destination": destination, "mode": mode}));
        }
        let document = json!({
            "version": 1,
            "kernel_alias": self.kernel,
            "egress_policy_alias": self.egress_policy,
            "attachments": attachments,
            "vm": Value::Object(vm),
        });
        let document: VmConfigDocument = serde_json::from_value(document)?;
        Ok(toml::to_string(&document)?)
    }
}
