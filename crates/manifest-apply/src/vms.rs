use crate::error::{Failure, at};
use firemage_errors::ExpectedContext;
use firemage_runtime::{ImportOptions, Runtime, VmPlan, VmUpdateDeferred};
use firemage_wire::{
    AppliedAction, AppliedResource, AppliedRun, ManifestApplied, ManifestDocument, VmAction,
    VmConfigDocument,
};

/// Server manifests refuse local disks; direct mode's entry points admit them.
pub(crate) const SERVER_IMPORT: ImportOptions = ImportOptions {
    allow_local: false,
    keep_address: true,
    rebuild: false,
};
const REASON_CHARS: usize = 1024;

/// One VM per name in the owner's library: an existing one converges through the edit
/// rules and keeps its id, address and runs; otherwise the document is imported as new.
pub(crate) async fn vms(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    options: ImportOptions,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    for vm in &document.vms {
        let key = vm.config.vm.name.as_str();
        let matches = firemage_queries::vms_by_name(&runtime.db, owner, key)
            .await
            .map_err(at(key))?;
        if matches.len() > 1 {
            return Err(at(key)(firemage_errors::conflict!(
                "ambiguous VM name {key:?}: {} VMs share it",
                matches.len()
            )));
        }
        let resource = match matches.first() {
            // A VM `prepare` left pending saved nothing; its routes wait with the rest of it.
            Some(_) if is_pending(applied, key) => continue,
            Some(row) => {
                converge(
                    runtime,
                    owner,
                    key,
                    vm.config.clone(),
                    &row.id,
                    options,
                    mode,
                )
                .await?
            }
            None if mode.is_plan() => AppliedResource::new(key, None, AppliedAction::Created),
            None => {
                let created = runtime
                    .import_vm_document(owner, vm.config.clone(), None, None, options)
                    .await
                    .map_err(at(key))?;
                tracing::info!(vm = %created.id, log_source = "config", name = key, "vm created by manifest");
                AppliedResource::new(key, Some(created.id), AppliedAction::Created)
            }
        };
        record(&mut applied.vms, resource);
    }
    Ok(())
}

/// Converges VM `id` to `config`: `unchanged`, `updated` with what changed, or `pending`
/// with the fields and reason its state refused. Any other refusal fails at `key`.
pub(crate) async fn converge(
    runtime: &Runtime,
    owner: &str,
    key: &str,
    config: VmConfigDocument,
    id: &str,
    options: ImportOptions,
    mode: crate::Mode<'_>,
) -> Result<AppliedResource, Failure> {
    if mode.is_plan() {
        return planned(runtime, owner, key, config, id, options).await;
    }
    let mut resource = AppliedResource::new(key, Some(id.into()), AppliedAction::Unchanged);
    match runtime
        .converge_vm_document(owner, config, id, options)
        .await
    {
        Ok(edit) if edit.fields.is_empty() => {
            tracing::debug!(vm = id, log_source = "config", "manifest left vm unchanged");
        }
        Ok(edit) => {
            tracing::info!(vm = id, log_source = "config", fields = ?edit.fields, live = edit.live, "manifest updated vm");
            resource.action = AppliedAction::Updated;
            resource.fields = edit.fields;
            resource.live = edit.live;
        }
        Err(error) => {
            let Some(deferred) = error.downcast_ref::<VmUpdateDeferred>() else {
                tracing::warn!(vm = id, log_source = "config", error = %format_args!("{error:#}"), "manifest could not converge vm");
                return Err(at(key)(error));
            };
            tracing::info!(vm = id, log_source = "config", fields = ?deferred.fields, "manifest change pending on vm state");
            resource.action = AppliedAction::Pending;
            resource.fields.clone_from(&deferred.fields);
            // Guest capability text can reach the reason; bound it by characters.
            resource.reason = Some(deferred.reason.chars().take(REASON_CHARS).collect());
        }
    }
    Ok(resource)
}

/// `converge` without writing: the action and fields it would report.
async fn planned(
    runtime: &Runtime,
    owner: &str,
    key: &str,
    config: VmConfigDocument,
    id: &str,
    options: ImportOptions,
) -> Result<AppliedResource, Failure> {
    let mut resource = AppliedResource::new(key, Some(id.into()), AppliedAction::Unchanged);
    match runtime
        .plan_vm_document(owner, config, id, options)
        .await
        .map_err(at(key))?
    {
        VmPlan::Unchanged => {}
        VmPlan::Updated(fields) => {
            resource.action = AppliedAction::Updated;
            resource.fields = fields;
        }
        VmPlan::Pending { fields, reason } => {
            resource.action = AppliedAction::Pending;
            resource.fields = fields;
            resource.reason = Some(reason.chars().take(REASON_CHARS).collect());
        }
    }
    Ok(resource)
}

/// Folds a VM's result into the entry `prepare` may have left: `pending` replaces it,
/// otherwise the stronger action wins, fields merge and either edit's `live` holds.
pub(crate) fn record(entries: &mut Vec<AppliedResource>, resource: AppliedResource) {
    let Some(entry) = entries.iter_mut().find(|entry| entry.key == resource.key) else {
        entries.push(resource);
        return;
    };
    if resource.action == AppliedAction::Pending {
        *entry = resource;
        return;
    }
    if entry.action == AppliedAction::Unchanged {
        entry.action = resource.action;
    }
    for field in resource.fields {
        if !entry.fields.contains(&field) {
            entry.fields.push(field);
        }
    }
    entry.live |= resource.live;
}

fn is_pending(applied: &ManifestApplied, key: &str) -> bool {
    applied
        .vms
        .iter()
        .any(|entry| entry.key == key && entry.action == AppliedAction::Pending)
}

/// Starts the named VMs in order, recording a started Job's run. A pending VM is refused before
/// any starts, since it would boot its old spec; a later failure leaves earlier VMs running.
pub(crate) async fn start(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    names: &[String],
    applied: &mut ManifestApplied,
) -> Result<(), Failure> {
    for name in names {
        if let Some(entry) = applied.vms.iter().find(|entry| entry.key == *name) {
            entry.ensure_runnable().map_err(at(name))?;
        }
    }
    for name in names {
        let key = name.as_str();
        let vm = document
            .vms
            .iter()
            .find(|vm| vm.config.vm.name == *name)
            .context_invalid(format!("start names unknown VM {name:?}"))
            .map_err(at(key))?;
        let entry = applied
            .vms
            .iter_mut()
            .find(|entry| entry.key == *name)
            .and_then(|entry| entry.id.clone().map(|id| (entry, id)))
            .context_invalid(format!("VM {name:?} was not applied"))
            .map_err(at(key))?;
        let (entry, id) = entry;
        let action = VmAction::Start {
            overrides: vm.overrides.clone(),
        };
        tracing::info!(vm = %id, log_source = "boot", "manifest starting vm");
        if let Err(error) = runtime.action(owner, &id, action).await {
            tracing::warn!(vm = %id, log_source = "boot", error = %format_args!("{error:#}"), "manifest start failed");
            return Err(at(key)(error));
        }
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
