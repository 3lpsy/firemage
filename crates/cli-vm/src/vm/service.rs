use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve, service_events};
use firemage_wire::{ServiceAttachment, ServiceAttachments};

#[derive(clap::Subcommand)]
pub enum Command {
    List {
        id: String,
    },
    Attach {
        id: String,
        map: String,
        route: String,
    },
    Detach {
        id: String,
        map: String,
        route: String,
    },
    Events {
        id: String,
        #[command(flatten)]
        filter: service_events::Filter,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => {
            let id = resolve::vm(backend, &id).await?;
            print(&backend.vm(&id).await?.spec.services)
        }
        Command::Events { id, mut filter } => {
            let id = resolve::vm(backend, &id).await?;
            anyhow::ensure!(
                filter.vm.is_none(),
                "vm service events uses its positional VM"
            );
            filter.vm = Some(id.clone());
            let filter = filter.build(backend, None).await?;
            print(&backend.vm_service_events(&id, &filter).await?)
        }
        Command::Attach { id, map, route } => change(backend, &id, &map, &route, true).await,
        Command::Detach { id, map, route } => change(backend, &id, &map, &route, false).await,
    }
}

async fn change(
    backend: &Backend,
    vm: &str,
    map: &str,
    route: &str,
    attach: bool,
) -> anyhow::Result<()> {
    let vm = backend.vm(&resolve::vm(backend, vm).await?).await?;
    let maps = backend.service_maps().await?;
    let map = maps
        .iter()
        .find(|item| item.id == map || item.definition.alias == map)
        .ok_or_else(|| anyhow::anyhow!("service map not found"))?;
    let route = map
        .definition
        .routes
        .iter()
        .find(|item| item.id == route || item.name == route)
        .ok_or_else(|| anyhow::anyhow!("service route not found"))?;
    let attachment = ServiceAttachment {
        service_map_id: map.id.clone(),
        route_id: route.id.clone(),
    };
    let expected = vm.spec.services;
    let mut services = expected.clone();
    if attach {
        anyhow::ensure!(
            !services.contains(&attachment),
            "service route already attached"
        );
        services.push(attachment);
    } else {
        anyhow::ensure!(
            services.contains(&attachment),
            "service route is not attached"
        );
        services.retain(|item| item != &attachment);
    }
    print(
        &backend
            .assign_services(
                &vm.id,
                ServiceAttachments {
                    services,
                    expected: Some(expected),
                },
            )
            .await?,
    )
}
