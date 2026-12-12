use crate::Core;
use firemage_outbound::RoutedClient;
use firemage_queries::ResourceAuthorization;
use firemage_request_signing::ResolvedSecrets;
use firemage_wire::OutboundConnection;

/// Owner-scoped outbound access to a resource's source, with the authority captured for it.
#[async_trait::async_trait]
pub trait Resources: Core {
    /// A client for `connection` that rechecks the owner, proxy and secrets until the body is
    /// consumed, with the secrets and the authorization it was captured under.
    async fn resource_client_captured(
        &self,
        owner: &str,
        connection: &OutboundConnection,
        destination_ca: Option<String>,
        destination_ca_name: Option<&str>,
        secret_names: &[String],
    ) -> anyhow::Result<(RoutedClient, ResolvedSecrets, ResourceAuthorization)>;
}
