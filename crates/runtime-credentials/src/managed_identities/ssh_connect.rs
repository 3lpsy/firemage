use crate::CredentialRuntime;
use firemage_outbound::transport::Stream;
use firemage_wire::TrustConfiguration;
use std::time::Duration;

impl CredentialRuntime {
    pub(super) async fn credential_ssh_route_revision(
        &self,
        owner: &str,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<Option<i64>> {
        match configuration.proxy_id() {
            Some(id) => Ok(Some(
                firemage_queries::upstream_proxy(self.db(), owner, id)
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
            return Err(firemage_errors::invalid!("SSH server trust required"));
        };
        self.host.ensure_explicit_trust_route(configuration)?;
        let mut proxy = match configuration.proxy_id() {
            Some(id) => {
                let row = firemage_queries::upstream_proxy(self.db(), owner, id).await?;
                Some(self.host.resolve_catalog_proxy(owner, &row).await?)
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
            return Err(firemage_errors::invalid!(
                "SSH authentication requires SSH server trust"
            ));
        };
        let host = host.trim_matches(['[', ']']);
        self.host.ensure_resource_owner(owner).await?;
        let connection = connection.as_ref().ok_or_else(|| {
            firemage_errors::invalid!(
                "SSH connection must explicitly select Direct or an owned proxy"
            )
        })?;
        let client = self
            .host
            .resource_client(owner, connection, None, &[])
            .await?;
        tokio::time::timeout(Duration::from_secs(15), client.connect_stream(host, *port))
            .await
            .map_err(|_| {
                firemage_errors::upstream!("SSH server connection timed out after 15 seconds")
            })?
    }
}
