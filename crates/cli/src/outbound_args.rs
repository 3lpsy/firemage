use crate::backend::Backend;
use firemage_wire::{DestinationDns, OutboundConnection, OutboundRoute};

#[derive(clap::Args)]
pub struct OutboundArgs {
    /// Owner-scoped proxy alias or ID; omitted uses a direct connection.
    #[arg(long)]
    proxy: Option<String>,
    /// Resolve destinations on the server or proxy; omitted uses the proxy default.
    #[arg(long, value_parser = ["server", "proxy"], requires = "proxy")]
    dns: Option<String>,
}
impl OutboundArgs {
    pub(crate) async fn resolve(self, backend: &Backend) -> anyhow::Result<OutboundConnection> {
        let mut connection = self.portable()?;
        if let OutboundRoute::Proxy { proxy } = &mut connection.route {
            *proxy = crate::resolve::proxy(backend, proxy).await?;
        }
        Ok(connection)
    }
    pub(crate) fn for_remote_source(
        self,
        is_remote: bool,
    ) -> anyhow::Result<Option<OutboundConnection>> {
        anyhow::ensure!(
            is_remote || self.proxy.is_none() && self.dns.is_none(),
            "proxy settings require a remote source"
        );
        if is_remote {
            Ok(Some(self.portable()?))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn portable(self) -> anyhow::Result<OutboundConnection> {
        let route = self
            .proxy
            .map_or(OutboundRoute::Direct, |proxy| OutboundRoute::Proxy {
                proxy,
            });
        let connection = OutboundConnection {
            route,
            dns: self.dns.map(|dns| {
                if dns == "proxy" {
                    DestinationDns::Proxy
                } else {
                    DestinationDns::Server
                }
            }),
        };
        connection.validate()?;
        Ok(connection)
    }
}
