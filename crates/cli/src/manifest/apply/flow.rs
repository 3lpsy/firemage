use crate::backend::Backend;
use anyhow::Context;
use firemage_wire::ManifestApply;
use std::path::{Path, PathBuf};

pub struct ApplyOptions {
    pub no_run: bool,
    pub from: Option<String>,
    pub quiet: bool,
    pub output_dir: PathBuf,
    pub timeout: u64,
}

/// `manifest apply` over the API: load, resolve and validate; push env-backed secrets and
/// file-backed kernels and assets; post the document with nothing to start; then start and
/// follow each VM in order, stopping at the first non-zero exit like `direct apply`.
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
    super::super::uploads::secrets(backend, &resolved).await?;
    super::super::uploads::push(backend, &plan.uploads).await?;
    let applied = backend
        .apply_manifest(&ManifestApply {
            document: plan.document.clone(),
            start: Some(Vec::new()),
        })
        .await?;
    crate::print(&applied)?;
    eprintln!("applied {}", path.display());
    if options.no_run {
        return Ok(());
    }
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
