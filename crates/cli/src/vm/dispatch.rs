use super::Command;
use crate::backend::Backend;
use firemage_wire::VmAction;

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.vms().await?),
        Command::Get { id } => {
            crate::print(&backend.vm(&crate::resolve::vm(backend, &id).await?).await?)
        }
        Command::Create {
            vm,
            input,
            replace,
            start,
            wait,
            timeout,
            exit_code,
            flags,
        } => {
            // The flags define the VM itself; per-run overrides belong to `vm start`.
            anyhow::ensure!(start || flags.is_empty(), "outputs require --start");
            anyhow::ensure!(
                input.is_empty() || vm.file.is_some(),
                "--input applies to --file specs"
            );
            let vm = match (vm.file.clone(), vm.is_by_fields()) {
                // A raw spec is defined as is; ids inside it are the caller's business.
                (Some(file), false) => {
                    anyhow::ensure!(!replace, "--replace applies to VMs defined by name");
                    let spec = super::spec::spec(&file, input)?;
                    if let Some(direct) = backend.direct().filter(|_| start) {
                        let scope = firemage_engine::Scope::from_specs([&spec]);
                        crate::direct::ensure_preflight(direct.engine.config(), &scope)?;
                    }
                    backend.define(spec).await?
                }
                _ => {
                    let toml = vm.document()?;
                    if let Some(direct) = backend.direct().filter(|_| start) {
                        let doc = firemage_runtime::parse_vm_config(&toml)?;
                        let scope = firemage_engine::Scope::from_specs([&doc.vm]);
                        crate::direct::ensure_preflight(direct.engine.config(), &scope)?;
                    }
                    if replace {
                        crate::upsert::vm_document(backend, toml, None).await?
                    } else {
                        backend.import_vm(toml, None).await?
                    }
                }
            };
            if !start {
                return crate::print(&vm);
            }
            eprintln!("VM {}", vm.id);
            super::start::start(backend, &vm.id, None, &flags, wait, timeout, exit_code).await
        }
        Command::Start {
            id,
            overrides,
            wait,
            timeout,
            exit_code,
            flags,
        } => {
            super::start::start(
                backend,
                &crate::resolve::vm(backend, &id).await?,
                overrides.build()?,
                &flags,
                wait,
                timeout,
                exit_code,
            )
            .await
        }
        Command::Import {
            file,
            name,
            replace,
        } => {
            let toml = std::fs::read_to_string(&file)?;
            if replace {
                crate::print(&crate::upsert::vm_document(backend, toml, name).await?)
            } else {
                crate::print(&backend.import_vm(toml, name).await?)
            }
        }
        Command::Export { id } => {
            print!(
                "{}",
                backend
                    .export_vm(&crate::resolve::vm(backend, &id).await?)
                    .await?
            );
            Ok(())
        }
        Command::Update { id, file, input } => crate::print(
            &backend
                .update(
                    &crate::resolve::vm(backend, &id).await?,
                    super::spec::spec(&file, input)?,
                )
                .await?,
        ),
        Command::Delete {
            id,
            delete_snapshots,
        } => {
            backend
                .delete_vm(&crate::resolve::vm(backend, &id).await?, delete_snapshots)
                .await
        }
        Command::Duplicate { id, name } => {
            firemage_wire::ensure_name(&name)?;
            crate::print(
                &backend
                    .duplicate_vm(&crate::resolve::vm(backend, &id).await?, &name)
                    .await?,
            )
        }
        Command::Stop { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Stop)
                .await?,
        ),
        Command::Pause { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Pause)
                .await?,
        ),
        Command::Resume { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Resume)
                .await?,
        ),
        Command::Shutdown { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Shutdown)
                .await?,
        ),
        Command::Refresh { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Refresh)
                .await?,
        ),
        Command::Prepare { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Prepare)
                .await?,
        ),
        Command::Launch { id } => crate::print(
            &backend
                .action(&crate::resolve::vm(backend, &id).await?, VmAction::Launch)
                .await?,
        ),
        Command::Wait {
            id,
            timeout,
            exit_code,
        } => {
            let client = backend.remote_only("vm wait")?;
            crate::print(
                &super::spec::wait(
                    client,
                    &crate::resolve::vm(backend, &id).await?,
                    timeout,
                    exit_code,
                )
                .await?,
            )
        }
        Command::Metadata { id, file } => {
            let value = crate::toml_file(&file)?;
            crate::print(
                &backend
                    .action(
                        &crate::resolve::vm(backend, &id).await?,
                        VmAction::Metadata { value },
                    )
                    .await?,
            )
        }
        Command::Api {
            id,
            method,
            path,
            file,
        } => {
            let client = backend.remote_only("vm api")?;
            let response: firemage_wire::RawResponse = client
                .post(
                    &format!(
                        "/v1/vms/{}/firecracker",
                        crate::resolve::vm(backend, &id).await?
                    ),
                    &firemage_wire::RawRequest {
                        method,
                        path,
                        body: file.as_deref().map(crate::toml_file).transpose()?,
                    },
                )
                .await?;
            anyhow::ensure!(
                (200..300).contains(&response.status),
                "Firecracker HTTP {}: {}",
                response.status,
                response.body
            );
            crate::print(&response.body)
        }
        Command::Logs {
            id,
            stream,
            run,
            follow,
        } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, run.as_deref()).await?;
            super::start::logs(backend, &vm, run.as_deref(), stream, follow).await
        }
        Command::LaunchPlan { id } => crate::print(
            &backend
                .launch_plan(&crate::resolve::vm(backend, &id).await?)
                .await?,
        ),
        Command::Egress(command) => super::egress::run(command, backend).await,
        Command::Snapshot(command) => super::snapshot::run(command, backend).await,
        Command::Attachment(command) => super::attachment::run(command, backend).await,
        Command::Run(command) => super::run::run(command, backend).await,
        Command::Network(command) => super::network::run(command, backend).await,
        Command::File(command) => super::file::run(command, backend).await,
    }
}
