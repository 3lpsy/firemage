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
    /// One line of plain text shown beside the name, up to 200 characters.
    #[arg(long)]
    pub description: Option<String>,
    /// job or persistent.
    #[arg(long, value_parser = ["job", "persistent"])]
    pub kind: Option<String>,
    /// Jobs: finished runs to keep, newest first; omitted keeps every run.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(firemage_wire::MAX_KEEP_LATEST)))]
    pub keep_latest: Option<u32>,
    /// OCI image reference for the root disk.
    #[arg(long)]
    pub image: Option<String>,
    /// Root image source proxy alias; omitted fetches directly.
    #[arg(long, requires = "image")]
    pub image_proxy: Option<String>,
    #[arg(long, requires = "image_proxy", value_parser = ["server", "proxy"])]
    pub image_dns: Option<String>,
    /// Root disk size for an OCI image.
    #[arg(long)]
    pub size_mib: Option<u64>,
    /// Kernel alias from the catalog.
    #[arg(long)]
    pub kernel: Option<String>,
    /// Ordered egress policy aliases; repeat this flag to append.
    #[arg(long)]
    pub egress_policy: Vec<String>,
    /// Network name; omitted addresses and MAC are assigned by the server.
    #[arg(long)]
    pub network: Option<String>,
    #[arg(long, requires = "network")]
    pub address: Option<std::net::Ipv4Addr>,
    #[arg(long, requires = "network")]
    pub address6: Option<std::net::Ipv6Addr>,
    #[arg(long, requires = "network")]
    pub mac: Option<String>,
    /// Asset attachment ALIAS:/guest/path[:MODE] (octal MODE, default 644).
    #[arg(long = "attach")]
    pub attachments: Vec<String>,
    /// Publish a service route as MAP:ROUTE, using catalog names.
    #[arg(long = "service")]
    pub services: Vec<String>,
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
    #[arg(long, conflicts_with = "userdata_asset")]
    pub userdata: Option<PathBuf>,
    /// Asset alias whose text is the userdata script; replacing the asset changes the next boot.
    #[arg(long)]
    pub userdata_asset: Option<String>,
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
            description,
            kind,
            keep_latest,
            image,
            image_proxy,
            image_dns,
            size_mib,
            kernel,
            egress_policy,
            network,
            address,
            address6,
            mac,
            attachments,
            services,
            monitor,
            vcpus,
            memory,
            command,
            userdata,
            userdata_asset,
            environment,
            security,
        } = self;
        name.is_some()
            || description.is_some()
            || kind.is_some()
            || keep_latest.is_some()
            || image.is_some()
            || image_proxy.is_some()
            || image_dns.is_some()
            || size_mib.is_some()
            || kernel.is_some()
            || !egress_policy.is_empty()
            || network.is_some()
            || address.is_some()
            || address6.is_some()
            || mac.is_some()
            || !attachments.is_empty()
            || !services.is_empty()
            || monitor.is_some()
            || vcpus.is_some()
            || memory.is_some()
            || command.is_some()
            || userdata.is_some()
            || userdata_asset.is_some()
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
        if let Some(description) = self.description {
            vm.insert("description".into(), json!(description));
        }
        vm.insert("kind".into(), json!(self.kind.as_deref().unwrap_or("job")));
        if let Some(keep) = self.keep_latest {
            vm.insert("keep_latest".into(), json!(keep));
        }
        if let Some(image) = self.image {
            let mut rootfs = json!({"kind": "oci", "image": image});
            rootfs["connection"] = json!(firemage_wire::OutboundConnection {
                route: self
                    .image_proxy
                    .map_or(firemage_wire::OutboundRoute::Direct, |proxy| {
                        firemage_wire::OutboundRoute::Proxy { proxy }
                    }),
                dns: self.image_dns.map(|dns| if dns == "proxy" {
                    firemage_wire::DestinationDns::Proxy
                } else {
                    firemage_wire::DestinationDns::Server
                }),
            });
            if let Some(size) = self.size_mib {
                rootfs["size_mib"] = json!(size);
            }
            vm.insert("rootfs".into(), rootfs);
        }
        if let Some(network) = self.network {
            let mut attachment = json!({"network": network});
            if let Some(mac) = self.mac {
                attachment["mac"] = json!(mac);
            }
            if let Some(address) = self.address {
                attachment["address"] = json!(address);
            }
            if let Some(address) = self.address6 {
                attachment["address6"] = json!(address);
            }
            vm.insert("network".into(), attachment);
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
        let services = self
            .services
            .iter()
            .map(|value| {
                let (name, route) = value
                    .split_once(':')
                    .ok_or_else(|| anyhow::anyhow!("--service needs MAP:ROUTE"))?;
                let reference = firemage_wire::ConfigServiceAttachment {
                    name: name.into(),
                    route: route.into(),
                };
                reference.ensure_valid()?;
                Ok(reference)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let document = json!({
            "version": 1,
            "kernel_alias": self.kernel,
            "egress_policy_aliases": self.egress_policy,
            "userdata_alias": self.userdata_asset,
            "attachments": attachments,
            "services": services,
            "vm": Value::Object(vm),
        });
        let document: VmConfigDocument = serde_json::from_value(document)?;
        Ok(toml::to_string(&document)?)
    }
}
