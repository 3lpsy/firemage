use crate::Runtime;
impl Runtime {
    /// Per-owner outbound credentials apply to server-side registry and asset downloads.
    pub(crate) fn private_hosts_resolver(&self) -> firemage_outbound::PublicResolver {
        firemage_outbound::PublicResolver::new(
            self.config
                .outbound_private_hosts
                .as_deref()
                .unwrap_or_default(),
        )
    }
    /// Host grants for a proxy, matched against its owner's current username and the proxy's alias.
    pub(crate) async fn delegated_hosts(
        &self,
        proxy: &firemage_orm::upstream_proxies::Model,
    ) -> anyhow::Result<firemage_wire::DelegatedHosts> {
        if self.dns_delegations().is_empty() {
            return Ok(Default::default());
        }
        let owner = firemage_queries::user(&self.db, &proxy.owner_id).await?;
        Ok(self.delegated_hosts_for(
            &firemage_wire::OwnerRef {
                id: &owner.id,
                username: &owner.username,
            },
            &firemage_wire::ProxyRef {
                id: &proxy.id,
                alias: &proxy.alias,
            },
        ))
    }
    /// The same grants matched against an owner and proxy the caller already read.
    pub(crate) fn delegated_hosts_for(
        &self,
        owner: &firemage_wire::OwnerRef,
        proxy: &firemage_wire::ProxyRef,
    ) -> firemage_wire::DelegatedHosts {
        firemage_wire::DelegatedHosts::granted(self.dns_delegations(), owner, proxy)
    }
    pub(crate) fn dns_delegations(&self) -> &[firemage_wire::OutboundDnsDelegation] {
        self.config
            .outbound_dns_delegations
            .as_deref()
            .unwrap_or_default()
    }
    /// Refuses a download whose URL or registry names a private literal IP.
    pub(crate) fn ensure_download_host(&self, asset: &firemage_wire::Asset) -> anyhow::Result<()> {
        let resolver = self.private_hosts_resolver();
        let host = match asset {
            firemage_wire::Asset::Remote { url, .. } => {
                let url = reqwest::Url::parse(url)?;
                url.host_str().unwrap_or_default().to_owned()
            }
            firemage_wire::Asset::Oci { image, .. } => registry_host(image),
            _ => return Ok(()),
        };
        resolver.ensure_literal(&host)
    }
}

// The registry part of an image reference without its port, as Docker resolves it.
fn registry_host(image: &str) -> String {
    let Some((first, _)) = image.split_once('/') else {
        return String::new();
    };
    if !(first.contains(['.', ':']) || first == "localhost") {
        return String::new();
    }
    match first
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        Some((ip, _)) => ip.to_owned(),
        None => first.split(':').next().unwrap_or_default().to_owned(),
    }
}
