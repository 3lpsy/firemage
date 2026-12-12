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
    mode: crate::Mode<'_>,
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
            Some(current) if mode.is_plan() => (current.id.clone(), AppliedAction::Updated),
            None if mode.is_plan() => {
                applied.upstream_proxies.push(AppliedResource::new(
                    key,
                    None,
                    AppliedAction::Created,
                ));
                continue;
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

/// Resolve every rule and tunnel proxy alias before comparing or writing policies.
pub(crate) async fn policies(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    proxies: &BTreeMap<String, String>,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    let existing = firemage_queries::egress_policies(&runtime.db, Some(owner)).await?;
    for policy in &document.egress {
        let key = policy.alias.as_str();
        let mut definition = policy.policy.clone();
        let pins = crate::resolve_policy_credentials(runtime, owner, document, &mut definition)
            .await
            .map_err(at(key))?;
        definition
            .map_proxy_references(|alias| {
                proxies.get(alias).cloned().ok_or_else(|| {
                    anyhow::Error::new(firemage_queries::NotFound("upstream proxy"))
                        .context(format!("upstream proxy {alias:?} not found"))
                })
            })
            .map_err(at(key))?;
        let input = EgressPolicyInput {
            alias: policy.alias.clone(),
            policy: definition,
        };
        let (id, action) = match existing.iter().find(|p| p.alias == policy.alias) {
            Some(current) if is_same(&current.spec, &input.policy) => {
                (current.id.clone(), AppliedAction::Unchanged)
            }
            Some(current) if mode.is_plan() => (current.id.clone(), AppliedAction::Updated),
            None if mode.is_plan() => {
                applied
                    .egress
                    .push(AppliedResource::new(key, None, AppliedAction::Created));
                continue;
            }
            Some(current) => {
                let update = EgressPolicyUpdate {
                    revision: u64::try_from(current.revision).map_err(|e| at(key)(e.into()))?,
                    input,
                };
                runtime
                    .update_egress_policy_pinned(owner, &current.id, update, &pins)
                    .await
                    .map_err(at(key))?;
                (current.id.clone(), AppliedAction::Updated)
            }
            None => {
                let row = runtime
                    .create_egress_policy_pinned(owner, input, &pins)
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

pub async fn apply_credential_policies(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<()> {
    let proxies = runtime
        .catalog_proxies(Some(owner))
        .await?
        .into_iter()
        .map(|row| (row.input.alias, row.id))
        .collect();
    let mut applied = ManifestApplied::default();
    policies(
        runtime,
        owner,
        document,
        &proxies,
        &mut applied,
        crate::Mode::Apply,
    )
    .await
    .map_err(|failure| failure.source)
}
