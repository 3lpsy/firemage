use super::ManifestDocument;
use crate::{OutboundRoute, ProviderSource};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CredentialBootstrapStep {
    SecretSource(String),
    Provider(String),
    Proxy(String),
}

impl ManifestDocument {
    /// Declared dependencies precede their consumers. Existing catalog references are checked at apply.
    pub fn credential_bootstrap(&self) -> anyhow::Result<Vec<CredentialBootstrapStep>> {
        use CredentialBootstrapStep::*;
        let mut graph = BTreeMap::new();
        for (name, source) in &self.secret_sources {
            crate::ensure_name(name)?;
            source
                .ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
            firemage_errors::ensure_valid!(
                self.secrets.contains(name),
                "remote Secret source must be declared in secrets"
            );
            graph.insert(
                SecretSource(name.clone()),
                vec![Provider(source.provider.clone())],
            );
        }
        for input in &self.credential_providers {
            let mut dependencies: Vec<_> = input
                .source
                .secret_names()
                .into_iter()
                .map(|name| SecretSource(name.into()))
                .collect();
            if let ProviderSource::VaultKv(provider) = &input.source
                && let OutboundRoute::Proxy { proxy } = &provider.connection.route
            {
                dependencies.push(Proxy(proxy.clone()));
            }
            graph.insert(Provider(input.name.clone()), dependencies);
        }
        for input in &self.upstream_proxies {
            let dependencies = input
                .proxy
                .username
                .iter()
                .chain(input.proxy.password.iter())
                .filter_map(|value| value.secret_name())
                .chain(input.ca_secret.as_deref())
                .map(|name| SecretSource(name.into()))
                .collect();
            graph.insert(Proxy(input.alias.clone()), dependencies);
        }
        let mut order = Vec::new();
        let mut pending = BTreeSet::new();
        let mut done = BTreeSet::new();
        for node in graph.keys() {
            visit(node, &graph, &mut pending, &mut done, &mut order)?;
        }
        Ok(order)
    }
}

fn visit(
    node: &CredentialBootstrapStep,
    graph: &BTreeMap<CredentialBootstrapStep, Vec<CredentialBootstrapStep>>,
    pending: &mut BTreeSet<CredentialBootstrapStep>,
    done: &mut BTreeSet<CredentialBootstrapStep>,
    order: &mut Vec<CredentialBootstrapStep>,
) -> anyhow::Result<()> {
    if done.contains(node) || !graph.contains_key(node) {
        return Ok(());
    }
    firemage_errors::ensure_valid!(
        pending.len() < 32,
        "manifest credential dependency chain exceeds 32 resources"
    );
    firemage_errors::ensure_valid!(
        pending.insert(node.clone()),
        "manifest credential dependency cycle at {node:?}"
    );
    for dependency in &graph[node] {
        visit(dependency, graph, pending, done, order)?;
    }
    pending.remove(node);
    done.insert(node.clone());
    order.push(node.clone());
    Ok(())
}
