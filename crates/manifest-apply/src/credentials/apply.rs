use super::catalog::{ensure_existing_trust, key_ids, proxy_ids, trust_differs, trust_input};
use crate::error::{Failure, at};
use firemage_errors::ExpectedContext;
use firemage_runtime::Runtime;
use firemage_wire::*;

/// Applies the trust section; failures retain its receipts in a downcastable `ApplyError`.
pub async fn apply_credential_trust(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<Vec<AppliedResource>> {
    let mut applied = ManifestApplied::default();
    if let Err(error) = trust(runtime, owner, document, &mut applied, crate::Mode::Apply).await {
        return Err(error.into_error("server_trust", applied).into());
    }
    Ok(applied.server_trust)
}

pub(crate) async fn trust(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    key_ids(runtime, owner, document).await?;
    let proxies = proxy_ids(runtime, owner).await?;
    for reference in &document.server_trust {
        let alias = &reference.input.alias;
        let input = trust_input(reference, &proxies).map_err(at(alias))?;
        let existing = runtime.server_trusts(owner).await.map_err(at(alias))?;
        let (id, action) = match existing.iter().find(|row| row.alias == input.alias) {
            Some(row) => {
                let differs = ensure_existing_trust(reference, &input, row).map_err(at(alias))?;
                if differs && mode.is_plan() {
                    (row.id.clone(), AppliedAction::Updated)
                } else if differs {
                    // Only the route changes, so the stored key and description stay.
                    let update = TrustUpdate {
                        generation: row.generation,
                        input: TrustInput {
                            description: row.description.clone(),
                            public_material_base64: None,
                            ..input
                        },
                        expected_fingerprints: row.fingerprints.clone(),
                    };
                    runtime
                        .update_server_trust(owner, &row.id, update)
                        .await
                        .map_err(at(alias))?;
                    (row.id.clone(), AppliedAction::Updated)
                } else {
                    (row.id.clone(), AppliedAction::Unchanged)
                }
            }
            None if mode.is_plan() => {
                applied.server_trust.push(AppliedResource::new(
                    alias,
                    None,
                    AppliedAction::Created,
                ));
                continue;
            }
            None => (
                runtime
                    .create_server_trust(owner, input)
                    .await
                    .map_err(at(alias))?
                    .id,
                AppliedAction::Created,
            ),
        };
        applied
            .server_trust
            .push(AppliedResource::new(alias, Some(id), action));
    }
    Ok(())
}

pub async fn resolve_policy_credentials(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    policy: &mut EgressPolicy,
) -> anyhow::Result<CredentialPins> {
    let providers = runtime.catalog_credential_providers(owner).await?;
    for reference in policy
        .http
        .iter_mut()
        .flat_map(|http| &mut http.rules)
        .filter_map(|rule| rule.signing.as_mut())
        .filter_map(|signing| signing.provider_reference_mut())
    {
        let provider = providers
            .iter()
            .find(|row| row.input.name == *reference)
            .context_invalid("unknown signing credential provider")?;
        firemage_errors::ensure_valid!(
            provider.input.source.is_aws_provider(),
            "signing requires an AWS credential provider"
        );
        *reference = provider.id.clone();
    }
    let pins = credential_pins(runtime, owner, document).await?;
    let keys = key_ids(runtime, owner, document).await?;
    let trusts = runtime.server_trusts(owner).await?;
    for selected in policy
        .http
        .iter_mut()
        .flat_map(|http| &mut http.rules)
        .filter_map(|rule| rule.client_identity.as_mut())
    {
        selected.identity_id = keys
            .get(&selected.identity_id)
            .context_invalid("unknown HTTPS client credential")?
            .clone();
        firemage_errors::ensure_state!(
            pins.identities.contains_key(&selected.identity_id),
            "credential changed during manifest resolution; retry apply"
        );
        if let Some(reference) = &mut selected.server_trust_id {
            *reference = trusts
                .iter()
                .find(|row| row.alias == *reference)
                .context_invalid("unknown TLS server trust")?
                .id
                .clone();
            firemage_errors::ensure_state!(
                pins.trusts.contains_key(reference),
                "server trust changed during manifest resolution; retry apply"
            );
        }
    }
    Ok(pins)
}

pub async fn credential_pins(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<CredentialPins> {
    let keys = key_ids(runtime, owner, document).await?;
    let identities = document
        .identities
        .iter()
        .map(|reference| {
            (
                keys[&reference.alias].clone(),
                reference.fingerprint.clone(),
            )
        })
        .collect();
    let mut pins = CredentialPins {
        identities,
        ..Default::default()
    };
    let trusts = runtime.server_trusts(owner).await?;
    let proxies = proxy_ids(runtime, owner).await?;
    for reference in &document.server_trust {
        let input = trust_input(reference, &proxies)?;
        let row = trusts
            .iter()
            .find(|row| row.alias == input.alias)
            .expected(
                firemage_errors::Kind::Conflict,
                "server trust disappeared after preflight",
            )?;
        // The trust section converged this record; a route changed since then fails closed.
        if ensure_existing_trust(reference, &input, row)? {
            return Err(trust_differs(&input.alias));
        }
        pins.trusts.insert(row.id.clone(), row.generation);
    }
    Ok(pins)
}
