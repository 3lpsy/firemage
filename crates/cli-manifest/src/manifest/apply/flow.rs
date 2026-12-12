use crate::manifest::uploads;
use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::print;
use firemage_manifest::Plan;
use firemage_wire::{
    AppliedAction, ManifestApplied, ManifestApply, ManifestPending, ManifestPreflight,
};
use std::path::{Path, PathBuf};

pub struct ApplyOptions {
    pub no_run: bool,
    pub from: Option<String>,
    pub quiet: bool,
    pub output_dir: PathBuf,
    pub timeout: u64,
    pub rebuild: bool,
}

/// `manifest apply` over the API: load, resolve and validate; refuse new names that break the
/// alias rule; have the server preflight the document; push env-backed secrets and file-backed
/// kernels and assets; post the document with nothing to start; then start and follow each VM
/// in order, stopping at the first non-zero exit like `direct apply`.
pub async fn apply(backend: &Backend, path: &Path, options: ApplyOptions) -> anyhow::Result<()> {
    let resolved = firemage_manifest::load(path)?.resolve()?;
    for warning in resolved.validate()? {
        eprintln!("warning: {warning}");
    }
    let plan = resolved.plan()?;
    plan.document.validate(false)?;
    let names: Vec<&str> = plan
        .document
        .vms
        .iter()
        .map(|vm| vm.config.vm.name.as_str())
        .collect();
    let first = match &options.from {
        Some(name) => names
            .iter()
            .position(|n| n == name)
            .with_context(|| format!("--from names no VM in the manifest: {name}"))?,
        None => 0,
    };
    super::names::ensure_new_names(backend, &plan.document).await?;
    let values = uploads::secret_values(backend, &resolved).await?;
    let pending = uploads::pending(&values, &plan.uploads);
    // A bad reference fails here, before any secret or upload changes on the server.
    backend
        .preflight_manifest(&ManifestPreflight {
            document: plan.document.clone(),
            pending: pending.clone(),
        })
        .await?;
    let applied = write_and_apply(backend, values, &plan, options.rebuild)
        .await
        .map_err(|error| match written(&pending) {
            Some(note) => error.context(note),
            None => error,
        })?;
    print(&applied)?;
    for entry in applied
        .vms
        .iter()
        .filter(|entry| entry.action == AppliedAction::Pending)
    {
        let reason = entry.reason.as_deref().unwrap_or("waiting for a restart");
        eprintln!("pending {}: {reason}", entry.key);
    }
    eprintln!("applied {}", path.display());
    if options.no_run {
        return Ok(());
    }
    ensure_runnable(&applied, &names[first..])?;
    for vm in plan.document.vms.iter().skip(first) {
        let name = &vm.config.vm.name;
        let id = applied
            .vms
            .iter()
            .find(|entry| &entry.key == name)
            .and_then(|entry| entry.id.clone())
            .with_context(|| format!("VM {name} was not applied"))?;
        eprintln!("running {name} ({id})");
        let outcome = super::run::follow(backend, &id, vm, &options).await?;
        outcome.report();
        if outcome.exit_code != 0 {
            std::process::exit(outcome.exit_code);
        }
    }
    Ok(())
}

/// Stores the preflighted secrets and uploads, then posts the document with nothing to start.
async fn write_and_apply(
    backend: &Backend,
    values: Vec<(&str, String)>,
    plan: &Plan,
    rebuild: bool,
) -> anyhow::Result<ManifestApplied> {
    uploads::put_secrets(backend, values).await?;
    uploads::push(backend, &plan.uploads).await?;
    backend
        .apply_manifest(&ManifestApply {
            document: plan.document.clone(),
            start: Some(Vec::new()),
            rebuild,
        })
        .await
}

/// Names what a failure after the first write may have left changed: nothing rolls back.
fn written(pending: &ManifestPending) -> Option<String> {
    let names: Vec<String> = pending
        .secrets
        .iter()
        .map(|name| format!("secret {name:?}"))
        .chain(
            pending
                .assets
                .iter()
                .map(|alias| format!("asset {alias:?}")),
        )
        .chain(
            pending
                .kernels
                .iter()
                .map(|name| format!("kernel {name:?}")),
        )
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "secrets and uploads may already be stored ({})",
            names.join(", ")
        )
    })
}

/// Refuses the first pending VM among `names` before any starts: it would boot its old spec.
fn ensure_runnable(applied: &ManifestApplied, names: &[&str]) -> anyhow::Result<()> {
    for name in names {
        if let Some(entry) = applied.vms.iter().find(|entry| entry.key == *name) {
            entry.ensure_runnable()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
