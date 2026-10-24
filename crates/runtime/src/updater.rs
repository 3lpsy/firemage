use crate::Runtime;

impl Runtime {
    /// Host-selected updater routes retain owner, DNS and credential checks for the entire body.
    pub async fn updater_client(
        &self,
        actor: &str,
        route: &firemage_config::OidcOutbound,
    ) -> anyhow::Result<firemage_outbound::RoutedClient> {
        route.validate()?;
        self.resource_client(
            route.owner.as_deref().unwrap_or(actor),
            &route.connection,
            None,
            &[],
        )
        .await
    }
}
