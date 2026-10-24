use super::{catalog::key_ids, credential_pins};
use crate::error::{Failure, at};
use anyhow::Context;
use firemage_runtime::Runtime;
use firemage_wire::*;
use std::collections::BTreeMap;

/// Applies VM grants; failures retain completed entries in a downcastable `ApplyError`.
pub async fn apply_credential_bindings(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<Vec<AppliedResource>> {
    let mut applied = ManifestApplied::default();
    if let Err(error) = bindings(runtime, owner, document, &mut applied).await {
        return Err(error.into_error("identity_bindings", applied).into());
    }
    Ok(applied.identity_bindings)
}

pub(crate) async fn bindings(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    let keys = key_ids(runtime, owner, document).await?;
    let pins = credential_pins(runtime, owner, document).await?;
    let trusts = runtime.server_trusts(owner).await?;
    for entry in &document.identity_bindings {
        let receipt = binding(runtime, owner, entry, &keys, &pins, &trusts)
            .await
            .map_err(at(&entry.vm))?;
        applied.identity_bindings.push(receipt);
    }
    Ok(())
}

async fn binding(
    runtime: &Runtime,
    owner: &str,
    entry: &ManifestIdentityBindings,
    keys: &BTreeMap<String, String>,
    pins: &CredentialPins,
    trusts: &[ServerTrust],
) -> anyhow::Result<AppliedResource> {
    let rows = firemage_queries::vms_by_name(&runtime.db, owner, &entry.vm).await?;
    anyhow::ensure!(
        rows.len() == 1,
        "VM credential binding requires exactly one matching VM"
    );
    let vm = &rows[0];
    let current = runtime.vm_identity_bindings(owner, &vm.id).await?;
    let mut bindings = entry.bindings.clone();
    for binding in &mut bindings {
        binding.identity_id = keys
            .get(&binding.identity_id)
            .context("unknown credential")?
            .clone();
        anyhow::ensure!(
            pins.identities.contains_key(&binding.identity_id),
            "credential changed during manifest resolution; retry apply"
        );
        if let Some(ssh) = &mut binding.ssh {
            ssh.trust_id = trusts
                .iter()
                .find(|row| row.alias == ssh.trust_id)
                .context("unknown SSH server trust")?
                .id
                .clone();
            anyhow::ensure!(
                pins.trusts.contains_key(&ssh.trust_id),
                "server trust changed during manifest resolution; retry apply"
            );
        }
    }
    bindings.sort_by(|a, b| a.alias.cmp(&b.alias));
    let mut previous: Vec<_> = current
        .bindings
        .iter()
        .map(|binding| &binding.input)
        .collect();
    previous.sort_by(|a, b| a.alias.cmp(&b.alias));
    let same = previous.into_iter().eq(bindings.iter());
    let action = if same {
        AppliedAction::Unchanged
    } else {
        runtime
            .set_vm_identity_bindings_pinned(
                owner,
                &vm.id,
                IdentityBindingsUpdate {
                    revision: current.revision,
                    bindings,
                },
                pins,
            )
            .await?;
        AppliedAction::Updated
    };
    Ok(AppliedResource::new(&entry.vm, Some(vm.id.clone()), action))
}
