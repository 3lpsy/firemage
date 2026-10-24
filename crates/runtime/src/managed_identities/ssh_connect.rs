use crate::Runtime;
use firemage_outbound::transport::Stream;
use firemage_wire::TrustConfiguration;
use std::time::Duration;

impl Runtime {
    pub(super) async fn credential_ssh_route_revision(
        &self,
        owner: &str,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<Option<i64>> {
        match configuration.proxy_id() {
            Some(id) => Ok(Some(
                firemage_queries::upstream_proxy(&self.db, owner, id)
                    .await?
                    .revision,
            )),
            None => Ok(None),
        }
    }

    pub(crate) async fn credential_ssh_proxy(
        &self,
        owner: &str,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<Option<firemage_egress_policy::UpstreamProxy>> {
        let TrustConfiguration::Ssh { connection, .. } = configuration else {
            anyhow::bail!("SSH server trust required");
        };
        self.ensure_explicit_trust_route(configuration)?;
        let mut proxy = match configuration.proxy_id() {
            Some(id) => {
                let row = firemage_queries::upstream_proxy(&self.db, owner, id).await?;
                Some(self.resolve_catalog_proxy(owner, &row).await?)
            }
            None => None,
        };
        if let Some(connection) = connection
            && let Some(proxy) = &mut proxy
        {
            proxy.dns = connection.effective_dns(Some(proxy.dns))?;
        }
        Ok(proxy)
    }

    pub(crate) async fn connect_credential_ssh(
        &self,
        owner: &str,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<Stream> {
        let TrustConfiguration::Ssh {
            host,
            port,
            connection,
            ..
        } = configuration
        else {
            anyhow::bail!("SSH authentication requires SSH server trust");
        };
        let host = host.trim_matches(['[', ']']);
        self.ensure_resource_owner(owner).await?;
        let connection = connection.as_ref().ok_or_else(|| {
            anyhow::anyhow!("SSH connection must explicitly select Direct or an owned proxy")
        })?;
        let client = self.resource_client(owner, connection, None, &[]).await?;
        tokio::time::timeout(Duration::from_secs(15), client.connect_stream(host, *port))
            .await
            .map_err(|_| anyhow::anyhow!("SSH server connection timed out after 15 seconds"))?
    }
}

#[cfg(test)]
#[path = "../tests/managed_ssh_route_tests.rs"]
mod tests;
