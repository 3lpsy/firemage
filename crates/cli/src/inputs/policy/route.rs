use firemage_wire::{DestinationDns, OutboundConnection, OutboundRoute};

#[derive(Default)]
pub(super) struct Options {
    route: Option<OutboundRoute>,
    dns: Option<DestinationDns>,
}

impl Options {
    pub fn consume(&mut self, option: &str) -> anyhow::Result<bool> {
        if option.starts_with("upstream=") {
            anyhow::bail!(
                "legacy upstream= is retired; use route=direct or route=proxy:ALIAS with optional dns=server|proxy"
            );
        }
        if let Some(value) = option.strip_prefix("route=") {
            anyhow::ensure!(self.route.is_none(), "route repeated");
            self.route = Some(parse(value)?);
        } else if let Some(value) = option.strip_prefix("dns=") {
            anyhow::ensure!(self.dns.is_none(), "dns repeated");
            self.dns = Some(match value {
                "server" => DestinationDns::Server,
                "proxy" => DestinationDns::Proxy,
                _ => anyhow::bail!("dns must be server or proxy"),
            });
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub fn connection(self) -> anyhow::Result<OutboundConnection> {
        let connection = OutboundConnection {
            route: self.route.unwrap_or(OutboundRoute::Direct),
            dns: self.dns,
        };
        connection.validate()?;
        Ok(connection)
    }
}

fn parse(value: &str) -> anyhow::Result<OutboundRoute> {
    if value == "direct" {
        return Ok(OutboundRoute::Direct);
    }
    let proxy = if let Some(id) = value.strip_prefix("proxy-id:") {
        firemage_wire::ensure_asset_id(id)?;
        id.to_owned()
    } else if let Some(alias) = value.strip_prefix("proxy:") {
        let alias = super::escape::decode(alias)?;
        firemage_wire::ensure_asset_alias(&alias)?;
        alias
    } else {
        anyhow::bail!("route must be direct, proxy:ALIAS or proxy-id:UUID");
    };
    Ok(OutboundRoute::Proxy { proxy })
}
