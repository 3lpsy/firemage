use crate::{EgressPolicy, HttpProxy};
use firemage_errors::ExpectedContext;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRevision {
    pub id: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleOrigin {
    pub policy: PolicyRevision,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedHttpRule {
    pub origin: RuleOrigin,
    pub ca_pem: Option<String>,
}

/// Local defaults are captured before flattening; the matcher keeps global deny precedence.
pub fn compose_policies(
    parts: Vec<(PolicyRevision, EgressPolicy)>,
    http_port: u16,
) -> anyhow::Result<EgressPolicy> {
    firemage_errors::ensure_valid!(
        parts.len() <= 32,
        "at most 32 egress policies may be attached"
    );
    let mut result = EgressPolicy::default();
    let mut names = BTreeMap::new();
    let mut ports = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for (source, policy) in parts {
        firemage_errors::ensure_valid!(
            ids.insert(source.id.clone()),
            "duplicate policy attachment: {}",
            source.id
        );
        policy
            .validate()
            .context_invalid(format!("policy {}", source.id))?;
        result.sources.push(source.clone());
        if let Some(http) = policy.http {
            if let Some(other) = ports.insert(http_port, source.id.clone()) {
                firemage_errors::ensure_valid!(
                    result.http.is_some(),
                    "listener port {http_port} conflicts between policies {other} and {}",
                    source.id
                );
            }
            let combined = result.http.get_or_insert_with(|| HttpProxy {
                port: http_port,
                rules: Vec::new(),
                upstream_ca_pem: None,
            });
            for (index, mut rule) in http.rules.into_iter().enumerate() {
                rule.resolved = Some(ResolvedHttpRule {
                    origin: RuleOrigin {
                        policy: source.clone(),
                        index,
                    },
                    ca_pem: http.upstream_ca_pem.clone(),
                });
                combined.rules.push(rule);
            }
        }
        for (index, mut rule) in policy.socks.into_iter().enumerate() {
            rule.origin = Some(RuleOrigin {
                policy: source.clone(),
                index,
            });
            result.socks.push(rule);
        }
        for (index, mut tunnel) in policy.tunnels.into_iter().enumerate() {
            if let Some(other) = names.insert(tunnel.name.clone(), source.id.clone()) {
                return Err(firemage_errors::invalid!(
                    "tunnel {} conflicts between policies {other} and {}",
                    tunnel.name,
                    source.id
                ));
            }
            if let Some(other) = ports.insert(tunnel.listen_port, source.id.clone()) {
                return Err(firemage_errors::invalid!(
                    "listener port {} conflicts between policies {other} and {}",
                    tunnel.listen_port,
                    source.id
                ));
            }
            tunnel.origin = Some(RuleOrigin {
                policy: source.clone(),
                index,
            });
            result.tunnels.push(tunnel);
        }
    }
    result
        .validate()
        .context_invalid("composed egress policies")?;
    Ok(result)
}
