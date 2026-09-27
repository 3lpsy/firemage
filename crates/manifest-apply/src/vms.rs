use crate::error::{Failure, at};
use anyhow::Context;
use firemage_runtime::{ImportOptions, Runtime};
use firemage_wire::{
    AppliedAction, AppliedResource, AppliedRun, ManifestApplied, ManifestDocument, VmAction,
};

/// One VM per name in the owner's library: an existing one is replaced through the edit
/// rules and keeps its id, address and runs; otherwise the document is imported as new.
pub(crate) async fn vms(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    let options = ImportOptions {
        allow_local: false,
        keep_address: true,
    };
    for vm in &document.vms {
        let key = vm.config.vm.name.as_str();
        let matches = firemage_queries::vms_by_name(&runtime.db, owner, key)
            .await
            .map_err(at(key))?;
        if matches.len() > 1 {
            return Err(at(key)(anyhow::anyhow!(
                "ambiguous VM name {key:?}: {} VMs share it",
                matches.len()
            )));
        }
        let existing_id = matches.first().map(|row| row.id.as_str());
        let imported = runtime
            .import_vm_document(owner, vm.config.clone(), None, existing_id, options)
            .await
            .map_err(at(key))?;
        let action = if existing_id.is_some() {
            AppliedAction::Updated
        } else {
            AppliedAction::Created
        };
        applied
            .vms
            .push(AppliedResource::new(key, Some(imported.id), action));
    }
    Ok(())
}

/// Starts the named VMs in order with their entry's overrides; a started Job records the
/// run it began. A start failure leaves the earlier VMs running.
pub(crate) async fn start(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    names: &[String],
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    for name in names {
        let key = name.as_str();
        let vm = document
            .vms
            .iter()
            .find(|vm| vm.config.vm.name == *name)
            .with_context(|| format!("start names unknown VM {name:?}"))
            .map_err(at(key))?;
        let entry = applied
            .vms
            .iter_mut()
            .find(|entry| entry.key == *name)
            .and_then(|entry| entry.id.clone().map(|id| (entry, id)))
            .with_context(|| format!("VM {name:?} was not applied"))
            .map_err(at(key))?;
        let (entry, id) = entry;
        let action = VmAction::Start {
            overrides: vm.overrides.clone(),
        };
        runtime.action(owner, &id, action).await.map_err(at(key))?;
        if vm.config.vm.kind().is_job() {
            let runs = runtime.runs(owner, &id).await.map_err(at(key))?;
            entry.run = runs.runs.into_iter().next().map(|run| AppliedRun {
                id: run.id,
                number: run.number,
            });
        }
    }
    Ok(())
}
