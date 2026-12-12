use crate::error::{Failure, at};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, ManifestApplied, ManifestDocument, MountSource,
};

pub(crate) async fn apply(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    let providers = runtime.catalog_credential_providers(owner).await?;
    let proxies = firemage_queries::upstream_proxies(&runtime.db, Some(owner)).await?;
    for original in &document.mounts {
        let mut definition = original.clone();
        if let MountSource::S3 {
            credential_provider,
            upstream_proxy,
            connection,
            ..
        } = &mut definition.source
        {
            *credential_provider = providers
                .iter()
                .find(|row| {
                    row.input.name == *credential_provider || row.id == *credential_provider
                })
                .ok_or_else(|| {
                    firemage_errors::invalid!("mount credential provider reference not found")
                })?
                .id
                .clone();
            let selected_proxy = connection
                .as_mut()
                .and_then(|connection| match &mut connection.route {
                    firemage_wire::OutboundRoute::Proxy { proxy } => Some(proxy),
                    _ => None,
                })
                .or(upstream_proxy.as_mut());
            if let Some(reference) = selected_proxy {
                *reference = proxies
                    .iter()
                    .find(|row| row.alias == *reference || row.id == *reference)
                    .ok_or_else(|| {
                        firemage_errors::invalid!("mount upstream proxy reference not found")
                    })?
                    .id
                    .clone();
            }
        }
        runtime
            .validate_mount_source(owner, &mut definition)
            .await
            .map_err(at(&original.name))?;
        let previous = runtime
            .catalog_mounts(owner)
            .await?
            .into_iter()
            .find(|row| row.owner_id == owner && row.definition.name == definition.name);
        let (row, action) = match previous {
            Some(row) if row.definition == definition => (row, AppliedAction::Unchanged),
            Some(row) if mode.is_plan() => (row, AppliedAction::Updated),
            None if mode.is_plan() => {
                applied.mounts.push(AppliedResource::new(
                    &original.name,
                    None,
                    AppliedAction::Created,
                ));
                continue;
            }
            Some(row) => {
                let updated = runtime
                    .update_mount(
                        owner,
                        &row.id,
                        firemage_wire::MountUpdate {
                            revision: row.revision,
                            definition,
                        },
                    )
                    .await
                    .map_err(at(&original.name))?;
                (
                    runtime.mount_view(owner, updated).await?,
                    AppliedAction::Updated,
                )
            }
            None => {
                let created = runtime
                    .create_mount(owner, definition)
                    .await
                    .map_err(at(&original.name))?;
                (
                    runtime.mount_view(owner, created).await?,
                    AppliedAction::Created,
                )
            }
        };
        applied
            .mounts
            .push(AppliedResource::new(&original.name, Some(row.id), action));
    }
    Ok(())
}

pub async fn apply_mount_catalog(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> Result<ManifestApplied, crate::ApplyError> {
    let mut applied = crate::apply_credential_bootstrap(runtime, owner, document).await?;
    match apply(runtime, owner, document, &mut applied, crate::Mode::Apply).await {
        Ok(()) => Ok(applied),
        Err(error) => Err(error.into_error("mounts", applied)),
    }
}

pub(crate) async fn preflight(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    let providers = runtime.catalog_credential_providers(owner).await?;
    let mounts = runtime.catalog_mounts(owner).await?;
    for mount in &document.mounts {
        if let MountSource::S3 {
            credential_provider,
            upstream_proxy,
            connection,
            ..
        } = &mount.source
        {
            firemage_errors::ensure_valid!(
                providers
                    .iter()
                    .any(|row| row.id == *credential_provider
                        || row.input.name == *credential_provider)
                    || document
                        .credential_providers
                        .iter()
                        .any(|row| row.name == *credential_provider),
                "mount credential provider reference not found"
            );
            let selected_proxy = connection
                .as_ref()
                .and_then(|connection| match &connection.route {
                    firemage_wire::OutboundRoute::Proxy { proxy } => Some(proxy),
                    _ => None,
                })
                .or(upstream_proxy.as_ref());
            if let Some(proxy) = selected_proxy {
                firemage_errors::ensure_valid!(
                    document
                        .upstream_proxies
                        .iter()
                        .any(|row| row.alias == *proxy)
                        || firemage_queries::upstream_proxies(&runtime.db, Some(owner))
                            .await?
                            .iter()
                            .any(|row| row.id == *proxy || row.alias == *proxy),
                    "mount proxy reference not found"
                );
            }
        } else {
            runtime
                .validate_mount_source(owner, &mut mount.clone())
                .await?;
        }
    }
    for vm in &document.vms {
        for reference in &vm.config.mounts {
            firemage_errors::ensure_valid!(
                mounts
                    .iter()
                    .any(|row| row.definition.name == reference.name)
                    || document.mounts.iter().any(|row| row.name == reference.name),
                "VM mount reference not found"
            );
        }
    }
    Ok(())
}
