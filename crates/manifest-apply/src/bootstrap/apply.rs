use crate::{
    ApplyError,
    error::{Failure, at},
};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, CredentialBootstrapStep, CredentialProviderInput,
    ManifestApplied, ManifestDocument, OutboundRoute, ProviderSource, SecretSource,
    SecretSourceUpdate,
};

/// Reuses the same ordered bootstrap for server and direct manifests, with per-resource receipts.
pub async fn apply_credential_bootstrap(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> Result<ManifestApplied, ApplyError> {
    bootstrap(runtime, owner, document, crate::Mode::Apply).await
}

/// The bootstrap in `mode`; a plan stops at the first step that needs an earlier creation.
pub(crate) async fn bootstrap(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    mode: crate::Mode<'_>,
) -> Result<ManifestApplied, ApplyError> {
    let mut applied = ManifestApplied::default();
    if let Err(error) = super::preflight(runtime, owner, document).await {
        return Err(Failure::from(error).into_error("credentials", applied));
    }
    let steps = document
        .credential_bootstrap()
        .map_err(|error| Failure::from(error).into_error("credentials", applied.clone()))?;
    for step in steps {
        let (section, key, result) = match step {
            CredentialBootstrapStep::Proxy(alias) => {
                let single = ManifestDocument {
                    upstream_proxies: document
                        .upstream_proxies
                        .iter()
                        .filter(|row| row.alias == alias)
                        .cloned()
                        .collect(),
                    ..Default::default()
                };
                let result = crate::egress::proxies(runtime, owner, &single, &mut applied, mode)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.source);
                ("upstream_proxies", alias, result)
            }
            CredentialBootstrapStep::Provider(name) => {
                let result = match document
                    .credential_providers
                    .iter()
                    .find(|row| row.name == name)
                {
                    Some(input) => {
                        provider(runtime, owner, input.clone(), &mut applied, mode).await
                    }
                    None => Err(firemage_errors::conflict!("bootstrap provider is missing")),
                };
                ("credential_providers", name, result)
            }
            CredentialBootstrapStep::SecretSource(name) => {
                let result = match document.secret_sources.get(&name) {
                    Some(source) => {
                        secret(runtime, owner, &name, source.clone(), &mut applied, mode).await
                    }
                    None => Err(firemage_errors::conflict!(
                        "bootstrap secret source is missing"
                    )),
                };
                ("secret_sources", name, result)
            }
        };
        if let Err(error) = result {
            return Err(at(&key)(error).into_error(section, applied));
        }
    }
    Ok(applied)
}

async fn provider(
    runtime: &Runtime,
    owner: &str,
    mut input: CredentialProviderInput,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> anyhow::Result<()> {
    if let ProviderSource::VaultKv(vault) = &mut input.source
        && let OutboundRoute::Proxy { proxy } = &mut vault.connection.route
    {
        *proxy = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
            .await?
            .into_iter()
            .find(|row| row.alias == *proxy)
            .ok_or_else(|| firemage_errors::invalid!("manifest Vault proxy alias not found"))?
            .id;
    }
    let previous = runtime
        .catalog_credential_providers(owner)
        .await?
        .into_iter()
        .find(|row| row.input.name == input.name);
    let (row, action) = match previous {
        Some(row) if row.input.name == input.name && row.input.source == input.source => {
            (row, AppliedAction::Unchanged)
        }
        Some(row) if mode.is_plan() => (row, AppliedAction::Updated),
        None if mode.is_plan() => {
            applied.credential_providers.push(AppliedResource::new(
                &input.name,
                None,
                AppliedAction::Created,
            ));
            return Ok(());
        }
        Some(row) => (
            runtime
                .update_credential_provider(
                    owner,
                    &row.id,
                    firemage_wire::CredentialProviderUpdate {
                        revision: row.revision,
                        input,
                    },
                )
                .await?,
            AppliedAction::Updated,
        ),
        None => (
            runtime.create_credential_provider(owner, input).await?,
            AppliedAction::Created,
        ),
    };
    applied
        .credential_providers
        .push(AppliedResource::new(&row.input.name, Some(row.id), action));
    Ok(())
}

async fn secret(
    runtime: &Runtime,
    owner: &str,
    name: &str,
    mut source: firemage_wire::VaultKvSource,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> anyhow::Result<()> {
    source.provider = runtime
        .catalog_credential_providers(owner)
        .await?
        .into_iter()
        .find(|row| row.input.name == source.provider)
        .ok_or_else(|| firemage_errors::invalid!("manifest Vault provider name not found"))?
        .id;
    let store = runtime.secrets().await?;
    let current = store
        .list(owner)
        .await?
        .into_iter()
        .find(|row| row.name == name);
    let action = if current
        .as_ref()
        .is_some_and(|row| row.source == SecretSource::VaultKv(source.clone()))
    {
        AppliedAction::Unchanged
    } else if mode.is_plan() {
        if current.is_some() {
            AppliedAction::Updated
        } else {
            AppliedAction::Created
        }
    } else {
        store
            .put_source(
                owner,
                name,
                &SecretSourceUpdate {
                    revision: current.as_ref().map(|row| row.revision),
                    source,
                },
            )
            .await?;
        if current.is_some() {
            AppliedAction::Updated
        } else {
            AppliedAction::Created
        }
    };
    applied
        .secret_sources
        .push(AppliedResource::new(name, None, action));
    Ok(())
}
