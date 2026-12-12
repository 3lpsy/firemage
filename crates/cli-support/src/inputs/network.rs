use clap::Args;
use firemage_wire::{NetworkPolicy, NetworkSpec};
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    path::PathBuf,
};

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
    /// IPv6 allocation pool, for example fd70:1234::/64.
    #[arg(long)]
    pub subnet6: Option<ipnet::Ipv6Net>,
    #[arg(long)]
    pub gateway6: Option<Ipv6Addr>,
    #[arg(long)]
    pub host_address6: Option<Ipv6Addr>,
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
            || self.host_address.is_some()
            || self.subnet6.is_some()
            || self.gateway6.is_some()
            || self.host_address6.is_some();
        super::ensure_exclusive(self.file.is_some(), fields, "network")?;
        let spec = match self.file {
            Some(file) => crate::toml_file(&file)?,
            None => {
                let has_host = self.host_address.is_some() || self.host_address6.is_some();
                let policy = match self.policy.as_deref() {
                    Some("host-only") if has_host => NetworkPolicy::HostOnly {
                        address: self.host_address,
                        address6: self.host_address6,
                    },
                    Some("host-only") => {
                        anyhow::bail!("--policy host-only needs --host-address or --host-address6")
                    }
                    _ if has_host => anyhow::bail!("host address flags only apply to host-only"),
                    Some("firemage-only") => NetworkPolicy::FiremageOnly,
                    Some("unrestricted") => NetworkPolicy::Unrestricted,
                    None | Some("isolated") => NetworkPolicy::Isolated,
                    Some(other) => anyhow::bail!("unknown network policy {other}"),
                };
                NetworkSpec {
                    name: self
                        .name
                        .or_else(|| current.map(str::to_owned))
                        .ok_or_else(|| anyhow::anyhow!("--name is required"))?,
                    subnet: self.subnet,
                    gateway: self.gateway,
                    subnet6: self.subnet6,
                    gateway6: self.gateway6,
                    policy,
                }
            }
        };
        spec.validate()?;
        Ok(spec)
    }
}
