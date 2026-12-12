use super::{args::Command, material};
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, save_new};
use firemage_wire::*;

pub async fn resolve(backend: &Backend, name: &str) -> anyhow::Result<ManagedIdentity> {
    if ensure_identity_id(name).is_ok() {
        return backend.managed_identity(name).await;
    }
    ensure_identity_alias(name)?;
    backend
        .managed_identities()
        .await?
        .into_iter()
        .find(|row| row.alias == name)
        .ok_or_else(|| anyhow::anyhow!("credential not found"))
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => print(&backend.managed_identities().await?),
        Command::Get { name } => print(&resolve(backend, &name).await?),
        Command::Import(input) => print(
            &backend
                .import_managed_identity(input.input(backend).await?)
                .await?,
        ),
        Command::Validate(input) => print(
            &backend
                .validate_managed_identity(input.input(backend).await?)
                .await?,
        ),
        Command::Rotate { name, material } => {
            let current = resolve(backend, &name).await?;
            print(
                &backend
                    .rotate_managed_identity(
                        &current.id,
                        IdentityRotate {
                            generation: current.generation,
                            material: material.input(backend).await?,
                        },
                    )
                    .await?,
            )
        }
        Command::Certificate {
            name,
            file,
            asset,
            passphrase,
        } => {
            let current = resolve(backend, &name).await?;
            let asset = match asset {
                Some(value) => Some(firemage_cli_support::resolve::asset(backend, &value).await?),
                None => None,
            };
            print(
                &backend
                    .certify_managed_identity(
                        &current.id,
                        IdentityCertificateUpdate {
                            generation: current.generation,
                            certificate_base64: file
                                .as_deref()
                                .map(material::encoded)
                                .transpose()?,
                            certificate_asset_id: asset,
                            passphrase: material::passphrase(passphrase)?,
                        },
                    )
                    .await?,
            )
        }
        Command::Enable { name } => set_enabled(backend, &name, true).await,
        Command::Disable { name } => set_enabled(backend, &name, false).await,
        Command::Delete { name } => {
            backend
                .delete_managed_identity(&resolve(backend, &name).await?.id)
                .await
        }
        Command::Usage { name } => print(
            &backend
                .managed_identity_usage(&resolve(backend, &name).await?.id)
                .await?,
        ),
        Command::Unlock { name, vm, seconds } => {
            let row = resolve(backend, &name).await?;
            let vm_ids = resolve_vms(backend, vm).await?;
            anyhow::ensure!(
                (60..=86400).contains(&seconds),
                "unlock lifetime must be 60 to 86400 seconds"
            );
            let passphrase = material::prompt_passphrase()?;
            backend
                .unlock_managed_identity(
                    &row.id,
                    IdentityUnlock {
                        passphrase,
                        vm_ids,
                        lifetime_seconds: Some(seconds),
                    },
                )
                .await
        }
        Command::Lock { name, vm, all: _ } => {
            let row = resolve(backend, &name).await?;
            backend
                .lock_managed_identity(
                    &row.id,
                    IdentityLock {
                        vm_ids: resolve_vms(backend, vm).await?,
                    },
                )
                .await
        }
        Command::Check {
            name,
            vm,
            alias,
            authenticate,
        } => {
            let row = resolve(backend, &name).await?;
            let vm_id = firemage_cli_support::resolve::vm(backend, &vm).await?;
            print(
                &backend
                    .check_managed_identity(
                        &row.id,
                        IdentityCheck {
                            vm_id,
                            binding_alias: alias,
                            authenticate,
                        },
                    )
                    .await?,
            )
        }
        Command::Grants { vm } => print(
            &backend
                .vm_identity_bindings(&firemage_cli_support::resolve::vm(backend, &vm).await?)
                .await?,
        ),
        Command::Grant(input) => super::bindings::grant(backend, input).await,
        Command::Revoke { vm, alias } => super::bindings::revoke(backend, &vm, &alias).await,
        Command::Public { name, role, output } => {
            let row = resolve(backend, &name).await?;
            let material = row.active.public_material.iter().find(|item| item.role == role)
                .ok_or_else(|| anyhow::anyhow!("public material role not found; inspect the credential's public_material list"))?;
            save_new(
                &output,
                &backend.file_asset_content(&material.asset_id).await?,
            )
        }
        Command::Events {
            name,
            vm,
            page,
            per_page,
        } => {
            let identity = match name {
                Some(name) => Some(resolve(backend, &name).await?.id),
                None => None,
            };
            let vm = match vm {
                Some(vm) => Some(firemage_cli_support::resolve::vm(backend, &vm).await?),
                None => None,
            };
            let query = PageQuery {
                page,
                per_page,
                ..Default::default()
            };
            query.validate()?;
            let result: Page<IdentityEvent> = match backend {
                Backend::Direct(direct) => {
                    direct
                        .runtime()
                        .managed_identity_events(
                            &direct.owner,
                            &query,
                            identity.as_deref(),
                            vm.as_deref(),
                            None,
                        )
                        .await?
                }
                Backend::Remote(client) => {
                    let mut url = reqwest::Url::parse("http://localhost/v1/identity-events/page")?;
                    url.query_pairs_mut()
                        .append_pair("page", &page.to_string())
                        .append_pair("per_page", &per_page.to_string());
                    if let Some(id) = identity {
                        url.query_pairs_mut().append_pair("identity_id", &id);
                    }
                    if let Some(id) = vm {
                        url.query_pairs_mut().append_pair("vm_id", &id);
                    }
                    client
                        .get(&format!(
                            "{}?{}",
                            url.path(),
                            url.query().unwrap_or_default()
                        ))
                        .await?
                }
            };
            print(&result)
        }
    }
}

async fn set_enabled(backend: &Backend, name: &str, enabled: bool) -> anyhow::Result<()> {
    let row = resolve(backend, name).await?;
    print(
        &backend
            .update_managed_identity(
                &row.id,
                IdentityUpdate {
                    generation: row.generation,
                    alias: row.alias,
                    description: row.description,
                    enabled,
                },
            )
            .await?,
    )
}

async fn resolve_vms(backend: &Backend, names: Vec<String>) -> anyhow::Result<Vec<String>> {
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        ids.push(firemage_cli_support::resolve::vm(backend, &name).await?);
    }
    Ok(ids)
}
