use clap::Args;
use firemage_wire::{UpstreamProxy, UpstreamProxyInput, ValueSource};
use std::path::PathBuf;

/// `--file PROXY.toml`, or `--alias --endpoint [--proxy-username NAME --password-secret SECRET] [--ca-secret]`.
#[derive(Args, Clone, Default)]
pub struct ProxyArgs {
    /// An UpstreamProxyInput TOML file instead of the field flags.
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub alias: Option<String>,
    /// http://, https:// or socks5:// endpoint without credentials.
    #[arg(long)]
    pub endpoint: Option<String>,
    /// Destination DNS runs on the server or the selected proxy.
    #[arg(long, value_parser = ["server", "proxy"])]
    pub dns: Option<String>,
    /// Proxy login name (the global --username is the Firemage login).
    #[arg(long, requires = "password_secret")]
    pub proxy_username: Option<String>,
    /// Name of the vault secret holding the proxy password.
    #[arg(long, requires = "proxy_username")]
    pub password_secret: Option<String>,
    /// Name of the vault secret holding the proxy's PEM CA.
    #[arg(long)]
    pub ca_secret: Option<String>,
}

impl ProxyArgs {
    pub fn input(self) -> anyhow::Result<UpstreamProxyInput> {
        let fields = self.alias.is_some()
            || self.endpoint.is_some()
            || self.dns.is_some()
            || self.proxy_username.is_some()
            || self.password_secret.is_some()
            || self.ca_secret.is_some();
        super::ensure_exclusive(self.file.is_some(), fields, "upstream proxy")?;
        let input = match self.file {
            Some(file) => crate::toml_file(&file)?,
            None => UpstreamProxyInput {
                alias: self
                    .alias
                    .ok_or_else(|| anyhow::anyhow!("--alias is required"))?,
                proxy: UpstreamProxy {
                    ca_secret: None,
                    udp: None,
                    delegated_dns_hosts: Default::default(),
                    dns: match self.dns.as_deref().unwrap_or("server") {
                        "server" => firemage_wire::DestinationDns::Server,
                        "proxy" => firemage_wire::DestinationDns::Proxy,
                        _ => anyhow::bail!("invalid destination DNS setting"),
                    },
                    url: self
                        .endpoint
                        .ok_or_else(|| anyhow::anyhow!("--endpoint is required"))?,
                    username: self.proxy_username.map(ValueSource::Literal),
                    password: self.password_secret.map(|secret| ValueSource::Secret {
                        secret,
                        prefix: String::new(),
                    }),
                    ca_pem: None,
                },
                ca_secret: self.ca_secret,
            },
        };
        input.validate()?;
        Ok(input)
    }
}
