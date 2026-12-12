use crate::error::{Failure, at};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, KernelAlias, KernelImport, ManifestApplied, ManifestDocument,
};

/// Kernels are immutable by name: an existing one only has its alias aligned; an absent one
/// is imported from `url` using the acting administrator's source credentials.
pub(crate) async fn kernels(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    let existing = runtime.kernels().await?;
    for original in &document.kernels {
        let mut kernel = original.clone();
        resolve_connection(runtime, owner, &mut kernel.connection).await?;
        let key = kernel.name.as_str();
        let previous = existing.iter().find(|row| row.name == kernel.name);
        let source_changed = if let (Some(_), Some(connection), Some(url)) =
            (previous, &kernel.connection, &kernel.url)
        {
            let expected = firemage_wire::RemoteResourceSource {
                auth: Default::default(),
                git: None,
                resolved_commit: None,
                url: url.clone(),
                sha256: kernel.sha256.clone(),
                connection: connection.clone(),
            };
            let recorded = firemage_queries::resource_source(
                &runtime.db,
                firemage_wire::ResourceSourceKind::Kernel,
                &kernel.name,
            )
            .await?;
            match recorded {
                Some(row) if row.owner_id == owner => {
                    serde_json::from_str::<firemage_wire::RemoteResourceSource>(&row.source)
                        .map_err(anyhow::Error::from)?
                        != expected
                }
                _ => true,
            }
        } else {
            false
        };
        let action = match previous {
            Some(current)
                if !source_changed && current.alias.as_deref() == Some(kernel.alias.as_str()) =>
            {
                AppliedAction::Unchanged
            }
            Some(_) if mode.is_plan() => AppliedAction::Updated,
            None if mode.is_plan() => {
                // A reference to an absent kernel the caller does not upload fails as apply would.
                if kernel.url.is_none() && !mode.is_pending_kernel(key) {
                    return Err(at(key)(
                        anyhow::Error::new(firemage_queries::NotFound("kernel"))
                            .context(format!("kernel {key:?} not found")),
                    ));
                }
                AppliedAction::Created
            }
            Some(_) if !source_changed => {
                let alias = KernelAlias {
                    alias: Some(kernel.alias.clone()),
                };
                runtime.alias_kernel(key, &alias).await.map_err(at(key))?;
                AppliedAction::Updated
            }
            _ => {
                let url = kernel.url.clone().ok_or_else(|| {
                    anyhow::Error::new(firemage_queries::NotFound("kernel"))
                        .context(format!("kernel {key:?} not found"))
                });
                let input = KernelImport {
                    reimport: previous.is_some(),
                    connection: kernel.connection.clone(),
                    name: kernel.name.clone(),
                    alias: kernel.alias.clone(),
                    url: url.map_err(at(key))?,
                    sha256: kernel.sha256.clone().unwrap_or_default(),
                };
                runtime
                    .import_kernel(owner, &input)
                    .await
                    .map_err(at(key))?;
                if previous.is_some() {
                    AppliedAction::Updated
                } else {
                    AppliedAction::Created
                }
            }
        };
        applied
            .kernels
            .push(AppliedResource::new(key, None, action));
    }
    Ok(())
}

pub(crate) use crate::catalog_assets::assets;

pub(crate) async fn resolve_connection(
    runtime: &Runtime,
    owner: &str,
    connection: &mut Option<firemage_wire::OutboundConnection>,
) -> anyhow::Result<()> {
    if let Some(connection) = connection {
        connection.validate()?;
        if let firemage_wire::OutboundRoute::Proxy { proxy } = &mut connection.route {
            *proxy = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
                .await?
                .into_iter()
                .find(|row| row.id == *proxy || row.alias == *proxy)
                .ok_or_else(|| firemage_errors::invalid!("resource proxy reference not found"))?
                .id;
        }
    }
    Ok(())
}

/// Shared direct/API catalog admission; file-backed entries must already have been uploaded.
pub async fn apply_resource_catalog(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> Result<ManifestApplied, crate::ApplyError> {
    let mut applied = ManifestApplied::default();
    let mode = crate::Mode::Apply;
    if let Err(error) = kernels(runtime, owner, document, &mut applied, mode).await {
        return Err(error.into_error("kernels", applied));
    }
    if let Err(error) = assets(runtime, owner, document, &mut applied, mode).await {
        return Err(error.into_error("assets", applied));
    }
    Ok(applied)
}
