use firemage_cli_manifest::uploads::{push, secrets};
use firemage_cli_support::backend::Backend;
use firemage_cli_support::upsert;
use firemage_doctor::Scope;
use std::path::Path;

/// `direct apply` flags; `rebuild` rebuilds existing VMs whose document names a new image.
pub struct Options {
    pub no_run: bool,
    pub from: Option<String>,
    pub quiet: bool,
    pub rebuild: bool,
}

/// Upserts every manifest resource by name or alias, then runs the VMs in order and stops
/// at the first failure. Re-running is idempotent.
pub async fn apply(backend: &Backend, path: &Path, options: Options) -> anyhow::Result<()> {
    let Options {
        no_run,
        from,
        quiet,
        rebuild,
    } = options;
    let direct = backend.require_direct()?;
    let resolved = firemage_manifest::load(path)?.resolve()?;
    for warning in resolved.validate()? {
        eprintln!("warning: {warning}");
    }
    let specs: Vec<_> = resolved.vms.iter().map(|vm| &vm.document.vm).collect();
    super::check::ensure(direct.engine.config(), &Scope::from_specs(specs))?;
    // Every new name that breaks the alias rule, before any section is written.
    let document = resolved.document();
    firemage_manifest_apply::ensure_new_names(direct.runtime(), &direct.owner, &document).await?;
    // A bad --from is a typo; refuse it before any resource changes, as `manifest apply` does.
    if let Some(from) = &from {
        anyhow::ensure!(
            resolved.vms.iter().any(|vm| &vm.document.vm.name == from),
            "--from names no VM in the manifest: {from}"
        );
    }
    firemage_manifest_apply::preflight_credentials(direct.runtime(), &direct.owner, &document)
        .await?;
    secrets(backend, &resolved).await?;
    firemage_manifest_apply::apply_credential_bootstrap(direct.runtime(), &direct.owner, &document)
        .await?;
    push(backend, &resolved.plan()?.uploads).await?;
    firemage_manifest_apply::apply_resource_catalog(direct.runtime(), &direct.owner, &document)
        .await?;
    for network in &resolved.networks {
        upsert::network(backend, network.clone()).await?;
    }
    firemage_manifest_apply::apply_credential_trust(direct.runtime(), &direct.owner, &document)
        .await?;
    firemage_manifest_apply::apply_credential_policies(direct.runtime(), &direct.owner, &document)
        .await?;
    firemage_manifest_apply::apply_mount_catalog(direct.runtime(), &direct.owner, &document)
        .await?;
    // Direct mode admits local disks, so a VM that drops a route converges with them.
    let options = firemage_runtime::ImportOptions {
        allow_local: true,
        keep_address: true,
        rebuild: false,
    };
    firemage_manifest_apply::apply_service_catalog(
        direct.runtime(),
        &direct.owner,
        &document,
        options,
    )
    .await?;
    let mut ids = Vec::new();
    for vm in &resolved.vms {
        let toml = toml::to_string(&vm.document)?;
        ids.push(upsert::vm_document(backend, toml, None, rebuild).await?.id);
    }
    firemage_manifest_apply::apply_credential_bindings(direct.runtime(), &direct.owner, &document)
        .await?;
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
        let outcome = firemage_cli_support::direct::run_vm(
            backend,
            &id,
            vm.overrides.clone(),
            &vm.outputs,
            quiet,
        )
        .await?;
        outcome.report();
        if outcome.exit_code != 0 {
            std::process::exit(outcome.exit_code);
        }
    }
    Ok(())
}
