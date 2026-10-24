use crate::error::{Failure, at};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, ManifestApplied, ManifestDocument, ServiceMapCreate,
    ServiceMapUpdate,
};

pub(crate) async fn apply(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    for original in &document.service_maps {
        let previous = runtime
            .service_maps(owner)
            .await?
            .into_iter()
            .find(|row| row.definition.alias == original.alias);
        let mut definition = original.clone();
        definition
            .normalize()
            .map_err(anyhow::Error::msg)
            .map_err(at(&original.alias))?;
        if let Some(previous) = &previous {
            // Portable route names retain catalog IDs across repeated applies.
            for route in &mut definition.routes {
                if let Some(existing) = previous
                    .definition
                    .routes
                    .iter()
                    .find(|old| old.name == route.name)
                {
                    route.id.clone_from(&existing.id);
                }
            }
        }
        let (row, action) = match previous {
            Some(row) if row.definition == definition => (row, AppliedAction::Unchanged),
            Some(row) => (
                runtime
                    .update_service_map(
                        owner,
                        &row.id,
                        ServiceMapUpdate {
                            revision: row.revision,
                            definition,
                            bindings: None,
                        },
                    )
                    .await
                    .map_err(at(&original.alias))?,
                AppliedAction::Updated,
            ),
            None => (
                runtime
                    .create_service_map(
                        owner,
                        ServiceMapCreate {
                            definition,
                            bindings: Vec::new(),
                        },
                    )
                    .await
                    .map_err(at(&original.alias))?,
                AppliedAction::Created,
            ),
        };
        applied
            .service_maps
            .push(AppliedResource::new(&original.alias, Some(row.id), action));
    }
    Ok(())
}

/// Detaches superseded routes, converging each such VM with `options`, then applies the maps.
pub async fn apply_service_catalog(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    options: firemage_runtime::ImportOptions,
) -> Result<ManifestApplied, crate::ApplyError> {
    let mut applied = ManifestApplied::default();
    if let Err(error) =
        crate::service_bindings::prepare(runtime, owner, document, &mut applied, options).await
    {
        return Err(error.into_error("vms", applied));
    }
    match apply(runtime, owner, document, &mut applied).await {
        Ok(()) => Ok(applied),
        Err(error) => Err(error.into_error("service_maps", applied)),
    }
}

pub(crate) async fn preflight(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    let policy = runtime.config.service_map_policy();
    let existing = firemage_queries::service_maps_all(&runtime.db).await?;
    let mut definitions = Vec::new();
    for row in existing {
        let definition: firemage_wire::ServiceMapDefinition = serde_json::from_str(&row.spec)?;
        if row.owner_id != owner
            || !document
                .service_maps
                .iter()
                .any(|map| map.alias == definition.alias)
        {
            definitions.push(definition);
        }
    }
    for map in &document.service_maps {
        policy
            .ensure_allowed(owner, map)
            .map_err(anyhow::Error::msg)?;
        for secret in map.secret_names() {
            // Bootstrap preflight validated these owner-scoped sources before this section.
            if !document.secret_sources.contains_key(secret) {
                firemage_queries::secret(&runtime.db, owner, secret).await?;
            }
        }
        anyhow::ensure!(
            !definitions
                .iter()
                .any(|other| map.listener.is_bind_conflicting(&other.listener)),
            "service listener is already reserved"
        );
        definitions.push(map.clone());
    }
    anyhow::ensure!(
        definitions.len() <= policy.max_maps as usize,
        "host service map limit reached"
    );
    Ok(())
}
