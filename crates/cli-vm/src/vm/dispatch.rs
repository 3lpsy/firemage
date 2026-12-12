use super::Command;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve, toml_file, upsert};
use firemage_wire::VmAction;

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Hardware(command) => crate::hardware::run_vm(command, backend).await,
        Command::List => print(&backend.vms().await?),
        Command::Get { id } => print(&backend.vm(&resolve::vm(backend, &id).await?).await?),
        Command::Create(args) => super::create::create(args, backend).await,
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
                &resolve::vm(backend, &id).await?,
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
            rebuild,
        } => {
            let toml = std::fs::read_to_string(&file)?;
            if replace {
                print(&upsert::vm_document(backend, toml, name, rebuild).await?)
            } else {
                print(&backend.import_vm(toml, name).await?)
            }
        }
        Command::Export { id } => {
            print!(
                "{}",
                backend.export_vm(&resolve::vm(backend, &id).await?).await?
            );
            Ok(())
        }
        Command::Update { id, file, input } => print(
            &backend
                .update(
                    &resolve::vm(backend, &id).await?,
                    super::spec::spec(&file, input)?,
                )
                .await?,
        ),
        Command::Delete {
            id,
            delete_snapshots,
        } => {
            backend
                .delete_vm(&resolve::vm(backend, &id).await?, delete_snapshots)
                .await
        }
        Command::Duplicate { id, name } => {
            firemage_wire::ensure_name(&name)?;
            print(
                &backend
                    .duplicate_vm(&resolve::vm(backend, &id).await?, &name)
                    .await?,
            )
        }
        Command::Rebuild {
            id,
            image,
            size_mib,
        } => super::volume::rebuild(backend, &id, image, size_mib).await,
        Command::Volume(command) => super::volume::run(command, backend).await,
        Command::Stop { id } => super::stop::stop(backend, &id).await,
        Command::Pause { id } => action(backend, &id, VmAction::Pause).await,
        Command::Resume { id } => action(backend, &id, VmAction::Resume).await,
        Command::Shutdown { id } => action(backend, &id, VmAction::Shutdown).await,
        Command::Refresh { id } => action(backend, &id, VmAction::Refresh).await,
        Command::Prepare { id } => action(backend, &id, VmAction::Prepare).await,
        Command::Launch { id } => action(backend, &id, VmAction::Launch).await,
        Command::Wait {
            id,
            timeout,
            exit_code,
        } => {
            let client = backend.remote_only("vm wait")?;
            print(
                &super::spec::wait(
                    client,
                    &resolve::vm(backend, &id).await?,
                    timeout,
                    exit_code,
                )
                .await?,
            )
        }
        Command::Metadata { id, file } => {
            let value = toml_file(&file)?;
            print(
                &backend
                    .action(
                        &resolve::vm(backend, &id).await?,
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
                    &format!("/v1/vms/{}/firecracker", resolve::vm(backend, &id).await?),
                    &firemage_wire::RawRequest {
                        method,
                        path,
                        body: file.as_deref().map(toml_file).transpose()?,
                    },
                )
                .await?;
            anyhow::ensure!(
                (200..300).contains(&response.status),
                "Firecracker HTTP {}: {}",
                response.status,
                response.body
            );
            print(&response.body)
        }
        Command::Logs {
            id,
            stream,
            run,
            follow,
            segment,
            full,
        } => {
            let vm = resolve::vm(backend, &id).await?;
            let run = resolve::run(backend, &vm, run.as_deref()).await?;
            let read = super::start::LogRead {
                run,
                stream,
                follow,
                segment,
                full,
            };
            super::start::logs(backend, &vm, read).await
        }
        Command::LaunchPlan { id } => print(
            &backend
                .launch_plan(&resolve::vm(backend, &id).await?)
                .await?,
        ),
        Command::Egress(command) => super::egress::run(command, backend).await,
        Command::Snapshot(command) => super::snapshot::run(command, backend).await,
        Command::Attachment(command) => super::attachment::run(command, backend).await,
        Command::Run(command) => super::run::run(command, backend).await,
        Command::Monitoring { id, level } => super::monitoring::run(backend, &id, &level).await,
        Command::Network(command) => super::network::run(command, backend).await,
        Command::Service(command) => super::service::run(command, backend).await,
        Command::File(command) => super::file::run(command, backend).await,
        Command::Shell(args) => super::shell::run(backend, args).await,
        Command::Attach(args) => super::attach::run(backend, args).await,
        Command::Session(command) => super::session::run(command, backend).await,
    }
}

async fn action(backend: &Backend, id: &str, action: VmAction) -> anyhow::Result<()> {
    let vm = resolve::vm(backend, id).await?;
    print(&backend.action(&vm, action).await?)
}
