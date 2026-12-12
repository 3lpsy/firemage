use crate::Runtime;
use firemage_wire::{ConfigServiceAttachment, ServiceAttachment, ServiceMapDefinition, VmSpec};

impl Runtime {
    pub async fn resolve_service_attachments(
        &self,
        owner: &str,
        inputs: &[ConfigServiceAttachment],
    ) -> anyhow::Result<Vec<ServiceAttachment>> {
        let mut attachments = Vec::new();
        for input in inputs {
            input.ensure_valid()?;
            let row = firemage_queries::service_map_by_alias(&self.db, owner, &input.name).await?;
            let definition: ServiceMapDefinition = serde_json::from_str(&row.spec)?;
            let route = definition
                .routes
                .iter()
                .find(|route| route.name == input.route)
                .ok_or_else(|| firemage_errors::invalid!("service route not found"))?;
            attachments.push(ServiceAttachment {
                service_map_id: row.id,
                route_id: route.id.clone(),
            });
        }
        firemage_wire::validate_service_attachments(&attachments)?;
        Ok(attachments)
    }

    pub(crate) async fn validate_service_dependencies(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        firemage_wire::validate_service_attachments(&spec.services)?;
        for attachment in &spec.services {
            let row =
                firemage_queries::service_map(&self.db, owner, &attachment.service_map_id).await?;
            let definition: ServiceMapDefinition = serde_json::from_str(&row.spec)?;
            self.validate_service_definition(owner, &definition).await?;
            let route = definition
                .routes
                .iter()
                .find(|route| route.id == attachment.route_id)
                .ok_or_else(|| firemage_errors::invalid!("service route not found"))?;
            let network = spec
                .network
                .as_ref()
                .ok_or_else(|| firemage_errors::invalid!("service requires a managed network"))?;
            network.ensure_service_family(route.guest_family)?;
        }
        Ok(())
    }

    pub(crate) async fn validate_service_definition(
        &self,
        owner: &str,
        definition: &ServiceMapDefinition,
    ) -> anyhow::Result<()> {
        self.config
            .service_map_policy()
            .ensure_allowed(owner, definition)
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        for name in definition.secret_names() {
            firemage_queries::secret(&self.db, owner, name)
                .await
                .map_err(|_| firemage_errors::invalid!("service secret is unavailable"))?;
        }
        Ok(())
    }
}

/// New and renamed map aliases and route names follow the 0.23 rule; a stored map keeps its
/// alias, and route names it already holds stay valid whatever their route IDs.
pub(super) fn ensure_service_names(
    definition: &ServiceMapDefinition,
    previous: Option<&ServiceMapDefinition>,
) -> anyhow::Result<()> {
    let stored = previous.map(|map| map.alias.as_str());
    firemage_wire::ensure_alias_change("service map name", &definition.alias, stored)?;
    for route in &definition.routes {
        if !previous.is_some_and(|map| map.routes.iter().any(|old| old.name == route.name)) {
            firemage_wire::ensure_alias("service route name", &route.name)?;
        }
    }
    Ok(())
}
