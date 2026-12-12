use firemage_orm::vms;
use firemage_wire::{ServiceAttachment, ServiceBinding, ServiceMapDefinition, VmSpec};
use sea_orm::{ConnectionTrait, Set, prelude::*};

pub(super) async fn replace_bindings(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
    bindings: &[ServiceBinding],
) -> anyhow::Result<()> {
    let map = super::service_map(db, owner, id).await?;
    let definition: ServiceMapDefinition = serde_json::from_str(&map.spec)?;
    firemage_errors::ensure_valid!(
        bindings.len() <= definition.routes.len(),
        "too many service bindings"
    );
    let mut routes = std::collections::BTreeSet::new();
    let mut desired = std::collections::BTreeMap::<String, Vec<String>>::new();
    for binding in bindings {
        firemage_wire::ensure_asset_id(&binding.vm_id)?;
        firemage_errors::ensure_valid!(
            routes.insert(&binding.route_id)
                && definition
                    .routes
                    .iter()
                    .any(|route| route.id == binding.route_id),
            "invalid or duplicate service route binding"
        );
        desired
            .entry(binding.vm_id.clone())
            .or_default()
            .push(binding.route_id.clone());
    }
    let rows = vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .all(db)
        .await?;
    firemage_errors::ensure_valid!(
        desired
            .keys()
            .all(|id| rows.iter().any(|row| &row.id == id)),
        "VM not found"
    );
    for row in rows {
        let references: super::references::References = serde_json::from_str(&row.spec)?;
        if !desired.contains_key(&row.id)
            && !references
                .services
                .iter()
                .any(|service| service.service_map_id == id)
        {
            continue;
        }
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        let previous = spec.services.clone();
        spec.services
            .retain(|attachment| attachment.service_map_id != id);
        for route_id in desired.remove(&row.id).unwrap_or_default() {
            let route = definition
                .routes
                .iter()
                .find(|route| route.id == route_id)
                .ok_or_else(|| firemage_errors::invalid!("service route not found"))?;
            spec.network
                .as_ref()
                .ok_or_else(|| firemage_errors::invalid!("service requires a managed network"))?
                .ensure_service_family(route.guest_family)?;
            spec.services.push(ServiceAttachment {
                service_map_id: id.into(),
                route_id,
            });
        }
        if previous == spec.services {
            continue;
        }
        spec.validate()?;
        let mut active: vms::ActiveModel = row.into();
        active.spec = Set(serde_json::to_string(&spec)?);
        active.update(db).await?;
    }
    Ok(())
}
