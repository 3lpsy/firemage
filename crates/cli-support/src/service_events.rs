use crate::backend::Backend;
use firemage_wire::{ServiceEventFilter, ServiceEventPage};
use std::{io::Write, path::Path};

#[derive(clap::Args, Clone, Default)]
pub struct Filter {
    #[arg(long)]
    pub vm: Option<String>,
    /// Run UUID, or a number/latest/first when --vm is supplied.
    #[arg(long)]
    pub run: Option<String>,
    #[arg(long)]
    pub route: Option<String>,
    #[arg(long, value_parser=["tcp","udp","tls","http","websocket"])]
    pub protocol: Option<String>,
    #[arg(long, value_parser=["open","closed","interrupted"])]
    pub state: Option<String>,
    #[arg(long)]
    pub before: Option<i64>,
    #[arg(long)]
    pub limit: Option<u32>,
}

impl Filter {
    pub async fn build(
        self,
        backend: &Backend,
        map: Option<&str>,
    ) -> anyhow::Result<ServiceEventFilter> {
        let vm = match self.vm {
            Some(vm) => Some(crate::resolve::vm(backend, &vm).await?),
            None => None,
        };
        let run = if let Some(vm) = &vm {
            crate::resolve::run(backend, vm, self.run.as_deref()).await?
        } else {
            self.run
        };
        let route = match (self.route, map) {
            (Some(route), Some(map)) if uuid::Uuid::parse_str(&route).is_err() => {
                let definition = backend.service_map(map).await?.definition;
                Some(
                    definition
                        .routes
                        .into_iter()
                        .find(|r| r.name == route)
                        .ok_or_else(|| anyhow::anyhow!("service route not found"))?
                        .id,
                )
            }
            (route, _) => route,
        };
        let filter = ServiceEventFilter {
            vm,
            run,
            route,
            protocol: self.protocol,
            state: self.state,
            before: self.before,
            limit: self.limit,
        };
        filter.ensure_valid()?;
        Ok(filter)
    }
}

impl Backend {
    pub async fn service_events(
        &self,
        id: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        filter.ensure_valid()?;
        match self {
            Self::Remote(client) => client.service_events(id, filter).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .service_events(&direct.owner, id, filter)
                    .await
            }
        }
    }
    pub async fn vm_service_events(
        &self,
        id: &str,
        filter: &ServiceEventFilter,
    ) -> anyhow::Result<ServiceEventPage> {
        filter.ensure_valid()?;
        match self {
            Self::Remote(client) => client.vm_service_events(id, filter).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .vm_service_events(&direct.owner, id, filter)
                    .await
            }
        }
    }
    pub async fn clear_service_events(&self, id: &str) -> anyhow::Result<u64> {
        match self {
            Self::Remote(client) => client.clear_service_events(id).await,
            Self::Direct(direct) => {
                let count = direct
                    .runtime()
                    .clear_service_events(&direct.owner, id)
                    .await?;
                direct.record("service-map.events.clear", id).await?;
                Ok(count)
            }
        }
    }
}

pub async fn export(
    backend: &Backend,
    id: &str,
    mut filter: ServiceEventFilter,
    path: &Path,
) -> anyhow::Result<()> {
    anyhow::ensure!(!path.exists(), "output already exists");
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    filter.limit = Some(500);
    loop {
        let page = backend.service_events(id, &filter).await?;
        for event in page.events {
            serde_json::to_writer(&mut output, &event)?;
            output.write_all(b"\n")?;
        }
        let Some(cursor) = page.next_cursor else {
            break;
        };
        anyhow::ensure!(
            filter.before.is_none_or(|before| cursor < before),
            "invalid service event cursor"
        );
        filter.before = Some(cursor);
    }
    output.flush()?;
    output.as_file().sync_all()?;
    output.persist_noclobber(path)?;
    Ok(())
}
