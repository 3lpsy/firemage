use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::*;

pub async fn grant(backend: &Backend, args: super::args::Grant) -> anyhow::Result<()> {
    let row = super::command::resolve(backend, &args.name).await?;
    let vm = resolve::vm(backend, &args.vm).await?;
    let current = backend.vm_identity_bindings(&vm).await?;
    anyhow::ensure!(
        !current
            .bindings
            .iter()
            .any(|binding| binding.input.alias == args.alias),
        "binding alias already exists; revoke it before granting a replacement"
    );
    let ssh = if row.purpose == IdentityPurpose::SshAuth {
        let trust = args
            .trust
            .ok_or_else(|| anyhow::anyhow!("SSH authentication requires --trust"))?;
        Some(SshBindingPolicy {
            remote_users: args.user,
            trust_id: super::trust::resolve(backend, &trust).await?.id,
            require_host_bound: !args.allow_unbound,
        })
    } else {
        anyhow::ensure!(
            args.trust.is_none() && args.user.is_empty() && !args.allow_unbound,
            "SSH options require an SSH authentication credential"
        );
        None
    };
    let input = IdentityBindingInput {
        identity_id: row.id,
        alias: args.alias,
        purpose: row.purpose,
        enabled: true,
        ssh,
        configure_git: args.configure_git,
    };
    input.validate()?;
    let mut bindings: Vec<_> = current.bindings.into_iter().map(|row| row.input).collect();
    bindings.push(input);
    print(
        &backend
            .set_vm_identity_bindings(
                &vm,
                IdentityBindingsUpdate {
                    revision: current.revision,
                    bindings,
                },
            )
            .await?,
    )
}

pub async fn revoke(backend: &Backend, vm: &str, alias: &str) -> anyhow::Result<()> {
    ensure_identity_alias(alias)?;
    let vm = resolve::vm(backend, vm).await?;
    let current = backend.vm_identity_bindings(&vm).await?;
    anyhow::ensure!(
        current
            .bindings
            .iter()
            .any(|binding| binding.input.alias == alias),
        "binding alias not found"
    );
    let bindings = current
        .bindings
        .into_iter()
        .filter(|row| row.input.alias != alias)
        .map(|row| row.input)
        .collect();
    print(
        &backend
            .set_vm_identity_bindings(
                &vm,
                IdentityBindingsUpdate {
                    revision: current.revision,
                    bindings,
                },
            )
            .await?,
    )
}
