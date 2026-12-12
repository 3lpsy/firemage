//! `{client}` secret-name templates, expanded before a policy is stored.
use crate::{EgressPolicy, HttpRule, UpstreamRoute, ValueSource};
use anyhow::Result;
use std::collections::HashSet;

const PLACEHOLDER: &str = "{client}";

impl EgressPolicy {
    /// Expands `{client}` in secret names (headers, signing keys, inline proxy credentials):
    /// a rule using it becomes one rule per listed client, in place, each with `clients =
    /// [label]`. Idempotent; tunnels have no clients and cannot use it.
    pub fn expand_client_templates(&mut self) -> Result<()> {
        for tunnel in &mut self.tunnels {
            for source in inline_proxy_sources(&mut tunnel.upstream) {
                let is_template = is_template(source)
                    .map_err(|e| firemage_errors::invalid!("tunnel {}: {e}", tunnel.name))?;
                firemage_errors::ensure_valid!(
                    !is_template,
                    "tunnel {}: {PLACEHOLDER} in a secret name needs clients",
                    tunnel.name
                );
            }
        }
        let Some(http) = &mut self.http else {
            return Ok(());
        };
        let mut rules = Vec::with_capacity(http.rules.len());
        for (index, mut rule) in std::mem::take(&mut http.rules).into_iter().enumerate() {
            let number = index + 1;
            let mut is_templated = false;
            for source in rule.sources_mut() {
                is_templated |= is_template(source)
                    .map_err(|e| firemage_errors::invalid!("rule {number}: {e}"))?;
            }
            if !is_templated {
                rules.push(rule);
                continue;
            }
            firemage_errors::ensure_valid!(
                !rule.clients.is_empty(),
                "rule {number}: {PLACEHOLDER} in a secret name needs clients"
            );
            rule.ensure_clients()
                .map_err(|e| firemage_errors::invalid!("rule {number}: {e}"))?;
            let mut labels = HashSet::new();
            firemage_errors::ensure_valid!(
                rule.clients.iter().all(|label| labels.insert(label)),
                "rule {number}: duplicate client label"
            );
            for label in &rule.clients {
                let mut copy = rule.clone();
                copy.clients = vec![label.clone()];
                for source in copy.sources_mut() {
                    if let ValueSource::Secret { secret, .. } = source {
                        *secret = secret.replace(PLACEHOLDER, label);
                    }
                }
                rules.push(copy);
            }
        }
        http.rules = rules;
        Ok(())
    }
}

impl HttpRule {
    /// Every secret reference the rule carries.
    fn sources_mut(&mut self) -> Vec<&mut ValueSource> {
        let mut sources: Vec<&mut ValueSource> = self.headers.values_mut().collect();
        if let Some(signing) = &mut self.signing {
            sources.extend(signing.sources_mut());
        }
        sources.extend(inline_proxy_sources(&mut self.upstream));
        sources
    }
}

fn inline_proxy_sources(route: &mut Option<UpstreamRoute>) -> Vec<&mut ValueSource> {
    match route {
        Some(UpstreamRoute::Inline { proxy }) => proxy
            .username
            .iter_mut()
            .chain(proxy.password.iter_mut())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a secret name holds the placeholder; any other brace is an error.
fn is_template(source: &ValueSource) -> Result<bool> {
    let Some(name) = source.secret_name() else {
        return Ok(false);
    };
    firemage_errors::ensure_valid!(
        !name.replace(PLACEHOLDER, "").contains(['{', '}']),
        "secret names allow only the {PLACEHOLDER} placeholder"
    );
    Ok(name.contains(PLACEHOLDER))
}
