use firemage_runtime::Runtime;
use firemage_wire::{ManifestDocument, OutboundRoute, ProviderSource, SecretSource};
use std::collections::BTreeMap;

pub(crate) async fn preflight(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    document.credential_bootstrap()?;
    let mut proxies: BTreeMap<_, _> = firemage_queries::upstream_proxies(&runtime.db, Some(owner))
        .await?
        .into_iter()
        .map(|row| (row.alias, row.id))
        .collect();
    let mut providers: BTreeMap<_, _> = runtime
        .catalog_credential_providers(owner)
        .await?
        .into_iter()
        .map(|row| (row.input.name, row.id))
        .collect();
    for input in &document.upstream_proxies {
        proxies
            .entry(input.alias.clone())
            .or_insert_with(|| format!("manifest-proxy:{}", input.alias));
    }
    for input in &document.credential_providers {
        providers
            .entry(input.name.clone())
            .or_insert_with(|| format!("manifest-provider:{}", input.name));
    }
    let mut provider_sources = Vec::new();
    for input in &document.credential_providers {
        input.validate()?;
        let mut source = input.source.clone();
        if let ProviderSource::VaultKv(vault) = &mut source
            && let OutboundRoute::Proxy { proxy } = &mut vault.connection.route
        {
            *proxy = proxies
                .get(proxy)
                .ok_or_else(|| firemage_errors::invalid!("manifest Vault proxy alias not found"))?
                .clone();
        }
        if matches!(source, ProviderSource::Ec2ImdsV2 { .. }) {
            runtime.validate_provider_source(owner, &source).await?;
        }
        provider_sources.push((providers[&input.name].clone(), source));
    }
    let mut secret_sources = Vec::new();
    for (name, source) in &document.secret_sources {
        let mut source = source.clone();
        source.provider = providers
            .get(&source.provider)
            .ok_or_else(|| firemage_errors::invalid!("manifest Vault provider name not found"))?
            .clone();
        secret_sources.push((name.clone(), SecretSource::VaultKv(source)));
    }
    use firemage_queries::GraphReplacement;
    let replacements = provider_sources
        .iter()
        .map(|(id, source)| GraphReplacement::Provider(id, source))
        .chain(
            secret_sources
                .iter()
                .map(|(name, source)| GraphReplacement::Secret(name, source)),
        )
        .chain(document.upstream_proxies.iter().map(|input| {
            GraphReplacement::Proxy(
                &proxies[&input.alias],
                &input.proxy,
                input.ca_secret.as_deref(),
            )
        }))
        .collect::<Vec<_>>();
    firemage_queries::ensure_secret_graph_replacements(&runtime.db, owner, &replacements).await
}
