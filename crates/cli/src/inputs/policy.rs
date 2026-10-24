use clap::Args;
use firemage_wire::{EgressPolicy, HttpProxy};
use std::path::PathBuf;

mod escape;
mod route;
mod rule;
mod tunnel;

#[cfg(test)]
mod tests;

/// Portable policy input; each rule or tunnel names its upstream proxy by alias.
pub use firemage_manifest::PolicyEntry as PolicyFile;

/// Use --file or field flags. Rules and tunnels accept route=direct or
/// route=proxy:ALIAS, with optional dns=server|proxy. Omitted routes become Direct.
#[derive(Args, Clone)]
pub struct PolicyArgs {
    /// A policy TOML file instead of the field flags, read like a manifest entry: `${VAR}`
    /// comes from this environment and `{client}` templates expand.
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub alias: Option<String>,
    /// Guest-facing HTTP proxy port.
    #[arg(long, default_value_t = 3128)]
    pub http_port: u16,
    /// [deny] METHODS SCHEME://HOST[:PORT]/PATH [route=ROUTE] [dns=server|proxy] [timeout=SECS] [ips=CIDR,...] [HEADER=bearer:SECRET].
    /// Allow rules also accept rewrite=HOST, websocket=true|false and websocket-idle-timeout=SECONDS;
    /// every rule accepts clients=LABEL,...
    #[arg(long = "rule")]
    pub rules: Vec<String>,
    /// NAME:LISTEN_PORT:HOST:PORT [route=ROUTE] [dns=server|proxy] [ips=CIDR,...], or NAME:LISTEN_PORT:unix://GRANT.
    /// IPv6 hosts use brackets, for example relay:8443:[fd70::10]:443.
    #[arg(long = "tunnel")]
    pub tunnels: Vec<String>,
}

impl Default for PolicyArgs {
    fn default() -> Self {
        Self {
            file: None,
            alias: None,
            http_port: 3128,
            rules: Vec::new(),
            tunnels: Vec::new(),
        }
    }
}

impl PolicyArgs {
    pub fn file(self) -> anyhow::Result<PolicyFile> {
        let fields = self.alias.is_some()
            || !self.rules.is_empty()
            || !self.tunnels.is_empty()
            || self.http_port != 3128;
        super::ensure_exclusive(self.file.is_some(), fields, "egress policy")?;
        // A file reads like a manifest entry: `${VAR}`, CA file, `allowed_ips` default, templates.
        if let Some(file) = self.file {
            return firemage_manifest::read_policy_file(&file);
        }
        let rules = self
            .rules
            .iter()
            .map(|text| rule::parse(text))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let tunnels = self
            .tunnels
            .iter()
            .map(|text| tunnel::parse(text))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut policy = EgressPolicy {
            socks_listener: None,
            socks: Vec::new(),
            sources: Vec::new(),
            http: (!rules.is_empty()).then_some(HttpProxy {
                port: self.http_port,
                rules,
                upstream_ca_pem: None,
            }),
            tunnels,
        };
        policy.expand_client_templates()?;
        Ok(PolicyFile {
            alias: self
                .alias
                .ok_or_else(|| anyhow::anyhow!("--alias is required"))?,
            policy,
        })
    }
}
