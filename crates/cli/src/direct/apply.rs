use crate::backend::Backend;
use crate::manifest::uploads::{assets, kernels, policies, proxies, secrets};
use firemage_engine::Scope;
use std::path::Path;

/// Upserts every manifest resource by name or alias, then runs the VMs in order and stops
/// at the first failure. Re-running is idempotent.
pub async fn apply(
    backend: &Backend,
    path: &Path,
    no_run: bool,
    from: Option<String>,
    quiet: bool,
) -> anyhow::Result<()> {
    let direct = backend.direct().expect("direct backend");
    let resolved = firemage_manifest::load(path)?.resolve()?;
    for warning in resolved.validate()? {
        eprintln!("warning: {warning}");
    }
    let specs: Vec<_> = resolved.vms.iter().map(|vm| &vm.document.vm).collect();
    super::check::ensure(direct.engine.config(), &Scope::from_specs(specs))?;
    // A bad --from is a typo; refuse it before any resource changes, as `manifest apply` does.
    if let Some(from) = &from {
        anyhow::ensure!(
            resolved.vms.iter().any(|vm| &vm.document.vm.name == from),
            "--from names no VM in the manifest: {from}"
        );
    }
    secrets(backend, &resolved).await?;
    kernels(backend, &resolved).await?;
    assets(backend, &resolved).await?;
    for network in &resolved.networks {
        crate::upsert::network(backend, network.clone()).await?;
    }
    let proxies = proxies(backend, &resolved).await?;
    policies(backend, &resolved, &proxies).await?;
    let mut ids = Vec::new();
    for vm in &resolved.vms {
        let toml = toml::to_string(&vm.document)?;
        ids.push(crate::upsert::vm_document(backend, toml, None).await?.id);
    }
    eprintln!("applied {}", path.display());
    if no_run {
        return Ok(());
    }
    let mut skipping = from.is_some();
    for (vm, id) in resolved.vms.iter().zip(ids) {
        let name = &vm.document.vm.name;
        if skipping {
            skipping = from.as_deref() != Some(name.as_str());
            if skipping {
                continue;
            }
        }
        eprintln!("running {name} ({id})");
        let outcome =
            super::run::run_vm(backend, &id, vm.overrides.clone(), &vm.outputs, quiet).await?;
        outcome.report();
        if outcome.exit_code != 0 {
            std::process::exit(outcome.exit_code);
        }
    }
    Ok(())
}
