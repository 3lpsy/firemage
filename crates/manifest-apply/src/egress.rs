use crate::{
    error::{Failure, at},
    spec::is_same,
};
use firemage_runtime::Runtime;
use firemage_wire::{
    AppliedAction, AppliedResource, EgressPolicyInput, EgressPolicyUpdate, ManifestApplied,
    ManifestDocument, UpstreamProxyUpdate,
};
use std::collections::BTreeMap;

/// Upstream proxies by alias, updated at their current revision. Returns alias -> id for
/// the document's proxies and the owner's pre-existing ones.
pub(crate) async fn proxies(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<BTreeMap<String, String>, Failure> {
    let existing = firemage_queries::upstream_proxies(&runtime.db, Some(owner)).await?;
    let mut ids: BTreeMap<String, String> = existing
        .iter()
        .map(|proxy| (proxy.alias.clone(), proxy.id.clone()))
        .collect();
    for input in &document.upstream_proxies {
        let key = input.alias.as_str();
        let (id, action) = match existing.iter().find(|p| p.alias == input.alias) {
            Some(current)
                if is_same(&current.spec, &input.proxy) && current.ca_secret == input.ca_secret =>
            {
                (current.id.clone(), AppliedAction::Unchanged)
            }
            Some(current) => {
                let update = UpstreamProxyUpdate {
                    revision: u64::try_from(current.revision).map_err(|e| at(key)(e.into()))?,
                    input: input.clone(),
                };
                runtime
                    .update_upstream_proxy(owner, &current.id, update)
                    .await
                    .map_err(at(key))?;
                (current.id.clone(), AppliedAction::Updated)
            }
            None => {
                let row = runtime
                    .create_upstream_proxy(owner, input.clone())
                    .await
                    .map_err(at(key))?;
                (row.id, AppliedAction::Created)
            }
        };
        ids.insert(input.alias.clone(), id.clone());
        applied
            .upstream_proxies
            .push(AppliedResource::new(key, Some(id), action));
    }
    Ok(ids)
}

/// Egress policies by alias; the upstream proxy alias resolves through `proxies`.
pub(crate) async fn policies(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    proxies: &BTreeMap<String, String>,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    let existing = firemage_queries::egress_policies(&runtime.db, Some(owner)).await?;
    for policy in &document.egress {
        let key = policy.alias.as_str();
        let upstream_proxy_id = match &policy.upstream_proxy {
            Some(alias) => Some(proxies.get(alias).cloned().ok_or_else(|| {
                at(key)(
                    anyhow::Error::new(firemage_queries::NotFound("upstream proxy"))
                        .context(format!("upstream proxy {alias:?} not found")),
                )
            })?),
            None => None,
        };
        let input = EgressPolicyInput {
            alias: policy.alias.clone(),
            policy: policy.policy.clone(),
            upstream_proxy_id,
        };
        let (id, action) = match existing.iter().find(|p| p.alias == policy.alias) {
            Some(current)
                if is_same(&current.spec, &input.policy)
                    && current.upstream_proxy_id == input.upstream_proxy_id =>
            {
                (current.id.clone(), AppliedAction::Unchanged)
            }
            Some(current) => {
                let update = EgressPolicyUpdate {
                    revision: u64::try_from(current.revision).map_err(|e| at(key)(e.into()))?,
                    input,
                };
                runtime
                    .update_egress_policy(owner, &current.id, update)
                    .await
                    .map_err(at(key))?;
                (current.id.clone(), AppliedAction::Updated)
            }
            None => {
                let row = runtime
                    .create_egress_policy(owner, input)
                    .await
                    .map_err(at(key))?;
                (row.id, AppliedAction::Created)
            }
        };
        applied
            .egress
            .push(AppliedResource::new(key, Some(id), action));
    }
    Ok(())
}
