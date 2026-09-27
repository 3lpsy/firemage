use clap::Args;
use firemage_wire::{
    EgressPolicy, HttpProxy, HttpRule, RuleAction, SchemeMatch, TcpTunnel, UPSTREAM_TIMEOUT_SECS,
    ValueSource,
};
use std::{collections::BTreeMap, path::PathBuf};

/// A policy file: `alias`, `policy` and the upstream proxy by `upstream_proxy` alias or
/// `upstream_proxy_id`, the same shape a manifest's `[[egress]]` entry has.
#[derive(serde::Deserialize)]
pub struct PolicyFile {
    pub alias: String,
    pub policy: EgressPolicy,
    #[serde(default)]
    pub upstream_proxy: Option<String>,
    #[serde(default)]
    pub upstream_proxy_id: Option<String>,
}

/// `--file POLICY.toml`, or `--alias` with `--rule` and `--tunnel` entries.
///
/// A rule is `[deny] METHODS URL [OPTION...]`: METHODS is `*` or comma-listed globs (`GET,P*`);
/// URL is `SCHEME://HOST[:PORT]/PATH` (SCHEME `any`, `http` or `https`; `*`-glob host); OPTION
/// is `Name=bearer:SECRET` or `Name=secret:SECRET[:PREFIX]` (percent escapes ok), `ips=CIDR,...`
/// for private destinations or `timeout=SECS` (1-3600, default 120); headers can't use those names.
/// A tunnel is `NAME:LISTEN_PORT:TARGET_HOST:TARGET_PORT`.
#[derive(Args, Clone, Default)]
pub struct PolicyArgs {
    /// A policy TOML file instead of the field flags.
    #[arg(short, long)]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub alias: Option<String>,
    /// Upstream proxy alias the policy routes through.
    #[arg(long, conflicts_with = "upstream_proxy_id")]
    pub upstream_proxy: Option<String>,
    #[arg(long)]
    pub upstream_proxy_id: Option<String>,
    /// Guest-facing HTTP proxy port.
    #[arg(long, default_value_t = 3128)]
    pub http_port: u16,
    #[arg(long = "rule")]
    pub rules: Vec<String>,
    #[arg(long = "tunnel")]
    pub tunnels: Vec<String>,
}

impl PolicyArgs {
    pub fn file(self) -> anyhow::Result<PolicyFile> {
        let fields = self.alias.is_some()
            || self.upstream_proxy.is_some()
            || self.upstream_proxy_id.is_some()
            || !self.rules.is_empty()
            || !self.tunnels.is_empty();
        super::ensure_exclusive(self.file.is_some(), fields, "egress policy")?;
        if let Some(file) = self.file {
            return crate::toml_file(&file);
        }
        let rules = self
            .rules
            .iter()
            .map(|text| parse_rule(text))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let tunnels = self
            .tunnels
            .iter()
            .map(|text| parse_tunnel(text))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(PolicyFile {
            alias: self
                .alias
                .ok_or_else(|| anyhow::anyhow!("--alias is required"))?,
            policy: EgressPolicy {
                http: (!rules.is_empty()).then_some(HttpProxy {
                    port: self.http_port,
                    rules,
                    upstream_ca_pem: None,
                }),
                tunnels,
                ..Default::default()
            },
            upstream_proxy: self.upstream_proxy,
            upstream_proxy_id: self.upstream_proxy_id,
        })
    }
}

fn parse_rule(text: &str) -> anyhow::Result<HttpRule> {
    let mut words = text.split_whitespace().peekable();
    let action = if words.peek() == Some(&"deny") {
        words.next();
        RuleAction::Deny
    } else if words.peek() == Some(&"allow") {
        words.next();
        RuleAction::Allow
    } else {
        RuleAction::Allow
    };
    let methods = words
        .next()
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: expected METHODS URL"))?;
    let methods = if methods == "*" {
        Vec::new()
    } else {
        methods
            .split(',')
            .map(|m| m.trim().to_ascii_uppercase())
            .collect()
    };
    let url = words
        .next()
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: expected a URL after the methods"))?;
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: URL needs SCHEME://HOST/PATH"))?;
    let scheme = match scheme {
        "any" | "*" => SchemeMatch::Any,
        "http" => SchemeMatch::Http,
        "https" => SchemeMatch::Https,
        other => anyhow::bail!("rule {text:?}: scheme {other:?} is not any, http or https"),
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    // A bare IPv6 literal keeps its colons; only `[v6]:PORT` and `host:PORT` carry a port.
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            (host, Some(port.parse::<u16>()?))
        }
        _ => (authority, None),
    };
    let host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    anyhow::ensure!(
        action == RuleAction::Allow || words.peek().is_none(),
        "rule {text:?}: deny rules take no headers or options"
    );
    let mut headers = BTreeMap::new();
    let mut allowed_ips = Vec::new();
    let mut timeout_secs = None;
    for header in words {
        if let Some(value) = header.strip_prefix("timeout=") {
            let secs = value
                .parse::<u32>()
                .ok()
                .filter(|secs| UPSTREAM_TIMEOUT_SECS.contains(secs))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "rule {text:?}: timeout must be {}-{} seconds",
                        UPSTREAM_TIMEOUT_SECS.start(),
                        UPSTREAM_TIMEOUT_SECS.end()
                    )
                })?;
            anyhow::ensure!(
                timeout_secs.replace(secs).is_none(),
                "rule {text:?}: timeout repeated"
            );
            continue;
        }
        if let Some(list) = header.strip_prefix("ips=") {
            for cidr in list.split(',').filter(|c| !c.is_empty()) {
                allowed_ips.push(
                    cidr.parse()
                        .map_err(|_| anyhow::anyhow!("rule {text:?}: bad CIDR {cidr:?}"))?,
                );
            }
            continue;
        }
        let (name, source) = header
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("rule {text:?}: header {header:?} needs Name=..."))?;
        let value = match source.split_once(':') {
            Some(("bearer", secret)) => ValueSource::Secret {
                secret: secret.into(),
                prefix: "Bearer ".into(),
            },
            Some(("secret", rest)) => {
                let (secret, prefix) = rest.split_once(':').unwrap_or((rest, ""));
                ValueSource::Secret {
                    secret: secret.into(),
                    prefix: percent_decode(prefix)?,
                }
            }
            _ => anyhow::bail!(
                "rule {text:?}: header {header:?} needs bearer:SECRET or secret:SECRET[:PREFIX]"
            ),
        };
        anyhow::ensure!(
            headers.insert(name.to_owned(), value).is_none(),
            "rule {text:?}: header {name} repeated"
        );
    }
    Ok(HttpRule {
        action,
        headers,
        signing: None,
        host: host.to_owned(),
        port,
        scheme,
        methods,
        path_prefix: path.to_owned(),
        allowed_ips,
        timeout_secs,
    })
}

fn parse_tunnel(text: &str) -> anyhow::Result<TcpTunnel> {
    let parts: Vec<&str> = text.split(':').collect();
    anyhow::ensure!(
        parts.len() == 4,
        "tunnel {text:?}: expected NAME:LISTEN_PORT:TARGET_HOST:TARGET_PORT"
    );
    Ok(TcpTunnel {
        name: parts[0].to_owned(),
        listen_port: parts[1].parse()?,
        target_host: parts[2].to_owned(),
        target_port: parts[3].parse()?,
        allowed_ips: Vec::new(),
    })
}

/// `%20`-style escapes, so a prefix with a trailing space survives word splitting.
fn percent_decode(text: &str) -> anyhow::Result<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| anyhow::anyhow!("invalid percent escape in {text:?}"))?;
            out.push(hex);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow::anyhow!("prefix {text:?} is not UTF-8"))
}
