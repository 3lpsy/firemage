use clap::Args;
use firemage_wire::{NetworkPolicy, NetworkSpec};
use std::{net::Ipv4Addr, path::PathBuf};

/// `--file NETWORK.toml`, or `--name --subnet --gateway [--policy MODE [--host-address IP]]`.
#[derive(Args, Clone, Default)]
pub struct NetworkArgs {
    /// A NetworkSpec TOML file instead of the field flags.
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub name: Option<String>,
    /// IPv4 subnet, for example 10.77.2.0/29.
    #[arg(long)]
    pub subnet: Option<ipnet::Ipv4Net>,
    #[arg(long)]
    pub gateway: Option<Ipv4Addr>,
    /// isolated (default), host-only, firemage-only or unrestricted.
    #[arg(long, value_parser = ["isolated", "host-only", "firemage-only", "unrestricted"])]
    pub policy: Option<String>,
    /// The one reachable host address of a host-only network.
    #[arg(long)]
    pub host_address: Option<Ipv4Addr>,
}

impl NetworkArgs {
    /// `current` is the name of the network `update` replaces, kept unless `--name` renames;
    /// an id is never written back as the name.
    pub fn spec(self, current: Option<&str>) -> anyhow::Result<NetworkSpec> {
        let current = current.filter(|value| firemage_wire::ensure_asset_id(value).is_err());
        let fields = self.name.is_some()
            || self.subnet.is_some()
            || self.gateway.is_some()
            || self.policy.is_some()
            || self.host_address.is_some();
        super::ensure_exclusive(self.file.is_some(), fields, "network")?;
        let spec = match self.file {
            Some(file) => crate::toml_file(&file)?,
            None => {
                let policy = match (self.policy.as_deref(), self.host_address) {
                    (Some("host-only"), Some(address)) => NetworkPolicy::HostOnly { address },
                    (Some("host-only"), None) => {
                        anyhow::bail!("--policy host-only needs --host-address")
                    }
                    (Some("firemage-only"), None) => NetworkPolicy::FiremageOnly,
                    (Some("unrestricted"), None) => NetworkPolicy::Unrestricted,
                    (None | Some("isolated"), None) => NetworkPolicy::Isolated,
                    (_, Some(_)) => anyhow::bail!("--host-address only applies to host-only"),
                    (Some(other), _) => anyhow::bail!("unknown network policy {other}"),
                };
                NetworkSpec {
                    name: self
                        .name
                        .or_else(|| current.map(str::to_owned))
                        .ok_or_else(|| anyhow::anyhow!("--name is required"))?,
                    subnet: self
                        .subnet
                        .ok_or_else(|| anyhow::anyhow!("--subnet is required"))?,
                    gateway: self
                        .gateway
                        .ok_or_else(|| anyhow::anyhow!("--gateway is required"))?,
                    policy,
                }
            }
        };
        spec.validate()?;
        Ok(spec)
    }
}
