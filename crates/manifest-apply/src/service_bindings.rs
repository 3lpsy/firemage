use crate::error::{Failure, at};
use firemage_runtime::{ImportOptions, Runtime};
use firemage_wire::{ManifestApplied, ManifestDocument, VmConfigDocument, VmSpec};
use std::collections::BTreeSet;

// Detach superseded bindings first so route removal and VM reassignment do not depend on order.
async fn plan(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    pending: &BTreeSet<String>,
) -> Result<Vec<Change>, Failure> {
    document.validate(true)?;
    super::services::preflight(runtime, owner, document, pending).await?;
    let maps = runtime.service_maps(owner).await?;
    let mut changes = Vec::new();
    let mut included = BTreeSet::new();
    for vm in &document.vms {
        let name = &vm.config.vm.name;
        let rows = firemage_queries::vms_by_name(&runtime.db, owner, name).await?;
        if rows.len() > 1 {
            return Err(at(name)(firemage_errors::conflict!(
                "ambiguous VM name {name:?}"
            )));
        }
        let Some(row) = rows.into_iter().next() else {
            continue;
        };
        included.insert(row.id.clone());
        let spec: VmSpec = serde_json::from_str(&row.spec).map_err(anyhow::Error::from)?;
        let mut held = BTreeSet::new();
        let mut retained = Vec::new();
        for attachment in &spec.services {
            let map = maps
                .iter()
                .find(|map| map.id == attachment.service_map_id)
                .ok_or_else(|| {
                    at(name)(firemage_errors::conflict!("service map is unavailable"))
                })?;
            let route = map
                .definition
                .routes
                .iter()
                .find(|route| route.id == attachment.route_id)
                .ok_or_else(|| {
                    at(name)(firemage_errors::conflict!("service route is unavailable"))
                })?;
            held.insert((map.definition.alias.as_str(), route.name.as_str()));
            if vm
                .config
                .services
                .iter()
                .any(|desired| desired.name == map.definition.alias && desired.route == route.name)
            {
                retained.push(attachment.clone());
            }
        }
        if retained != spec.services {
            // The detach is one edit with the VM's other changes; new routes wait for `vms`.
            let mut config = vm.config.clone();
            config
                .services
                .retain(|desired| held.contains(&(desired.name.as_str(), desired.route.as_str())));
            changes.push(Change {
                name: name.clone(),
                id: row.id,
                config,
            });
        }
    }
    for map in &maps {
        let next = document
            .service_maps
            .iter()
            .find(|next| next.alias == map.definition.alias);
        for binding in &map.attachments {
            if included.contains(&binding.vm_id) {
                continue;
            }
            let route = map
                .definition
                .routes
                .iter()
                .find(|route| route.id == binding.route_id)
                .ok_or_else(|| {
                    at(&map.definition.alias)(firemage_errors::conflict!(
                        "service route is unavailable"
                    ))
                })?;
            let removed =
                next.is_some_and(|next| !next.routes.iter().any(|next| next.name == route.name));
            let reassigned = document.vms.iter().any(|vm| {
                vm.config.services.iter().any(|desired| {
                    desired.name == map.definition.alias && desired.route == route.name
                })
            });
            if removed || reassigned {
                return Err(at(&map.definition.alias)(firemage_errors::conflict!(
                    "service route {:?} is attached to a VM outside this manifest",
                    route.name
                )));
            }
        }
    }
    Ok(changes)
}

struct Change {
    name: String,
    id: String,
    config: VmConfigDocument,
}

pub(crate) async fn ensure_valid(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    pending: &BTreeSet<String>,
) -> anyhow::Result<()> {
    plan(runtime, owner, document, pending)
        .await
        .map(|_| ())
        .map_err(|failure| failure.source)
}

pub(crate) async fn prepare(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    options: ImportOptions,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    let changes = plan(runtime, owner, document, &BTreeSet::new()).await?;
    for Change { name, id, config } in changes {
        let resource =
            crate::vms::converge(runtime, owner, &name, config, &id, options, mode).await?;
        crate::vms::record(&mut applied.vms, resource);
    }
    Ok(())
}
