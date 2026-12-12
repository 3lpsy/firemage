use firemage_wire::{TcpTunnel, TunnelDestination};

pub(super) fn parse(text: &str) -> anyhow::Result<TcpTunnel> {
    let mut words = text.split_whitespace();
    let target = words
        .next()
        .ok_or_else(|| anyhow::anyhow!("empty tunnel"))?;
    let parts: Vec<&str> = target.splitn(3, ':').collect();
    anyhow::ensure!(
        parts.len() == 3,
        "expected NAME:LISTEN_PORT:HOST:PORT or NAME:LISTEN_PORT:unix://GRANT"
    );
    let destination = if let Some(grant) = parts[2].strip_prefix("unix://") {
        TunnelDestination::Unix {
            grant: grant.to_owned(),
        }
    } else {
        let (host, port) = if let Some(literal) = parts[2].strip_prefix('[') {
            let (host, port) = literal
                .split_once("]:")
                .ok_or_else(|| anyhow::anyhow!("IPv6 tunnels use NAME:LISTEN_PORT:[IPv6]:PORT"))?;
            host.parse::<std::net::Ipv6Addr>()?;
            (host, port)
        } else {
            let (host, port) = parts[2]
                .split_once(':')
                .ok_or_else(|| anyhow::anyhow!("expected HOST:PORT"))?;
            anyhow::ensure!(
                !port.contains(':'),
                "IPv6 tunnels use NAME:LISTEN_PORT:[IPv6]:PORT"
            );
            (host, port)
        };
        TunnelDestination::Tcp {
            host: host.to_owned(),
            port: port.parse()?,
        }
    };
    let mut routing = super::route::Options::default();
    let mut allowed_ips = Vec::new();
    for option in words {
        if let Some(cidrs) = option.strip_prefix("ips=") {
            for cidr in cidrs.split(',') {
                allowed_ips.push(
                    cidr.parse()
                        .map_err(|_| anyhow::anyhow!("invalid tunnel CIDR {cidr:?}"))?,
                );
            }
            continue;
        }
        anyhow::ensure!(
            routing.consume(option)?,
            "tunnel {text:?}: unknown option {option:?}"
        );
    }
    Ok(TcpTunnel {
        origin: None,
        connection: Some(routing.connection()?),
        name: parts[0].to_owned(),
        listen_port: parts[1].parse()?,
        destination,
        allowed_ips,
        upstream: None,
    })
}
