use firemage_orm::vms;
use firemage_wire::{ServiceAttachment, ServiceVmReference};

// Read only this feature's fields so older VM schemas can still migrate.
#[derive(serde::Deserialize)]
pub(super) struct References {
    #[serde(default)]
    pub services: Vec<ServiceAttachment>,
}
use sea_orm::{ConnectionTrait, prelude::*};

pub async fn service_map_references(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<ServiceVmReference>> {
    super::service_map(db, owner, id).await?;
    let mut references = Vec::new();
    for row in vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .all(db)
        .await?
    {
        let spec: References = serde_json::from_str(&row.spec)?;
        references.extend(
            spec.services
                .into_iter()
                .filter(|item| item.service_map_id == id)
                .map(|item| ServiceVmReference {
                    vm_id: row.id.clone(),
                    route_id: item.route_id,
                }),
        );
    }
    Ok(references)
}

pub(crate) async fn validate_vm_services(
    db: &impl ConnectionTrait,
    row: &vms::Model,
) -> anyhow::Result<()> {
    let spec: References = serde_json::from_str(&row.spec)?;
    firemage_wire::validate_service_attachments(&spec.services)?;
    for attachment in &spec.services {
        let map = super::service_map(db, &row.owner_id, &attachment.service_map_id).await?;
        let definition: firemage_wire::ServiceMapDefinition = serde_json::from_str(&map.spec)?;
        let route = definition
            .routes
            .iter()
            .find(|route| route.id == attachment.route_id)
            .ok_or_else(|| firemage_errors::invalid!("service route not found"))?;
        let complete: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
        complete
            .network
            .as_ref()
            .ok_or_else(|| firemage_errors::invalid!("service requires a managed network"))?
            .ensure_service_family(route.guest_family)?;
        for reference in service_map_references(db, &row.owner_id, &map.id).await? {
            firemage_errors::ensure_state!(
                reference.vm_id == row.id || reference.route_id != attachment.route_id,
                "service route is already attached"
            );
        }
    }
    Ok(())
}
