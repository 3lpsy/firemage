use firemage_orm::{credential_providers, secrets, upstream_proxies};
use firemage_wire::{ProviderSource, SecretSource, UpstreamProxy};
use sea_orm::{Condition, ConnectionTrait, QuerySelect, prelude::*};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SecretDependency {
    Secret(String),
    Provider(String),
    Proxy(String),
}

#[derive(Clone, Copy)]
pub enum GraphReplacement<'a> {
    Secret(&'a str, &'a SecretSource),
    Provider(&'a str, &'a ProviderSource),
    Proxy(&'a str, &'a UpstreamProxy, Option<&'a str>),
}

type Edges = BTreeMap<SecretDependency, Vec<SecretDependency>>;

/// Call under a catalog writer transaction so concurrent edits cannot each introduce half a cycle.
pub async fn ensure_secret_graph(
    db: &impl ConnectionTrait,
    owner: &str,
    replacement: GraphReplacement<'_>,
) -> anyhow::Result<()> {
    ensure_secret_graph_replacements(db, owner, &[replacement]).await
}

/// Applies a complete prospective overlay without writing; mutations still need a writer fence.
pub async fn ensure_secret_graph_replacements(
    db: &impl ConnectionTrait,
    owner: &str,
    replacements: &[GraphReplacement<'_>],
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    let mut edges = Edges::new();
    let mut vault_providers = BTreeSet::new();
    for row in secrets::Entity::find()
        .filter(secrets::Column::OwnerId.eq(owner))
        .limit(4097)
        .all(db)
        .await?
    {
        let source: SecretSource = row
            .source
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        edges.insert(SecretDependency::Secret(row.name), secret_edges(&source));
    }
    for row in credential_providers::Entity::find()
        .filter(credential_providers::Column::OwnerId.eq(owner))
        .limit(4097)
        .all(db)
        .await?
    {
        let source: ProviderSource = serde_json::from_str(&row.spec)?;
        if matches!(source, ProviderSource::VaultKv(_)) {
            vault_providers.insert(row.id.clone());
        }
        edges.insert(SecretDependency::Provider(row.id), provider_edges(&source));
    }
    for row in upstream_proxies::Entity::find()
        .filter(upstream_proxies::Column::OwnerId.eq(owner))
        .limit(4097)
        .all(db)
        .await?
    {
        let proxy: UpstreamProxy = serde_json::from_str(&row.spec)?;
        edges.insert(
            SecretDependency::Proxy(row.id),
            proxy_edges(&proxy, row.ca_secret.as_deref()),
        );
    }
    for replacement in replacements.iter().copied() {
        match replacement {
            GraphReplacement::Secret(name, source) => {
                edges.insert(SecretDependency::Secret(name.into()), secret_edges(source));
            }
            GraphReplacement::Provider(id, source) => {
                vault_providers.remove(id);
                if matches!(source, ProviderSource::VaultKv(_)) {
                    vault_providers.insert(id.into());
                }
                edges.insert(
                    SecretDependency::Provider(id.into()),
                    provider_edges(source),
                );
            }
            GraphReplacement::Proxy(id, source, ca) => {
                edges.insert(SecretDependency::Proxy(id.into()), proxy_edges(source, ca));
            }
        }
    }
    firemage_errors::ensure_valid!(
        edges.len() <= 4096,
        "credential dependency graph exceeds 4096 resources"
    );
    for (node, dependencies) in &edges {
        if matches!(node, SecretDependency::Secret(_)) {
            for dependency in dependencies {
                if let SecretDependency::Provider(id) = dependency {
                    firemage_errors::ensure_valid!(
                        vault_providers.contains(id),
                        "Secret source requires a Vault provider owned by this account"
                    );
                }
            }
        }
    }
    let mut complete = BTreeMap::new();
    for node in edges.keys() {
        visit(node, &edges, &mut Vec::new(), &mut complete)?;
    }
    Ok(())
}

fn secret_edges(source: &SecretSource) -> Vec<SecretDependency> {
    match source {
        SecretSource::Stored => Vec::new(),
        SecretSource::VaultKv(source) => vec![SecretDependency::Provider(source.provider.clone())],
    }
}

fn provider_edges(source: &ProviderSource) -> Vec<SecretDependency> {
    let mut edges: Vec<_> = source
        .secret_names()
        .into_iter()
        .map(|name| SecretDependency::Secret(name.into()))
        .collect();
    if let ProviderSource::VaultKv(provider) = source
        && let firemage_wire::OutboundRoute::Proxy { proxy } = &provider.connection.route
    {
        edges.push(SecretDependency::Proxy(proxy.clone()));
    }
    edges
}

fn proxy_edges(proxy: &UpstreamProxy, ca: Option<&str>) -> Vec<SecretDependency> {
    proxy
        .username
        .iter()
        .chain(proxy.password.iter())
        .filter_map(|source| source.secret_name())
        .chain(ca)
        .map(|name| SecretDependency::Secret(name.into()))
        .collect()
}

fn visit(
    node: &SecretDependency,
    edges: &Edges,
    active: &mut Vec<SecretDependency>,
    complete: &mut BTreeMap<SecretDependency, usize>,
) -> anyhow::Result<usize> {
    if let Some(depth) = complete.get(node) {
        firemage_errors::ensure_valid!(
            active.len() + depth <= 32,
            "credential dependency graph exceeds depth 32"
        );
        return Ok(*depth);
    }
    firemage_errors::ensure_valid!(
        active.len() < 32,
        "credential dependency graph exceeds depth 32"
    );
    firemage_errors::ensure_valid!(
        !active.contains(node),
        "credential dependency cycle: {active:?} -> {node:?}"
    );
    let next = edges.get(node).ok_or_else(|| {
        firemage_errors::invalid!("credential dependency does not belong to this owner: {node:?}")
    })?;
    active.push(node.clone());
    let mut depth = 1;
    for node in next {
        depth = depth.max(1 + visit(node, edges, active, complete)?);
    }
    active.pop();
    complete.insert(node.clone(), depth);
    Ok(depth)
}

/// Serializes graph edits, including direct-mode writers in another process, before graph reads.
pub async fn reserve_secret_graph(db: &impl ConnectionTrait, owner: &str) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    use firemage_orm::users;
    let result = users::Entity::update_many()
        .col_expr(users::Column::Disabled, Expr::col(users::Column::Disabled))
        .filter(users::Column::Id.eq(owner))
        .filter(
            Condition::any()
                .add(users::Column::Disabled.eq(false))
                .add(users::Column::Id.eq(crate::DIRECT_OWNER_ID)),
        )
        .exec(db)
        .await?;
    firemage_errors::ensure_state!(result.rows_affected == 1, "credential owner is unavailable");
    Ok(())
}
