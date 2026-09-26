use crate::backend::Backend;
use firemage_wire::{Run, RunDelete, RunList};

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the runs of a Job VM, newest first.
    List {
        id: String,
    },
    Get {
        id: String,
        run: String,
    },
    /// Delete finished runs with their disks and logs.
    Delete {
        id: String,
        #[arg(required = true)]
        run: Vec<String>,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => crate::print(
            &backend
                .runs(&crate::resolve::vm(backend, &id).await?)
                .await?,
        ),
        Command::Get { id, run } => {
            let id = &crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, id, Some(&run)).await?;
            crate::print(&backend.run(id, &run.unwrap_or_default()).await?)
        }
        Command::Delete { id, run } => {
            let id = &crate::resolve::vm(backend, &id).await?;
            let mut ids = Vec::with_capacity(run.len());
            for reference in &run {
                ids.extend(crate::resolve::run(backend, id, Some(reference)).await?);
            }
            let deleted = backend.delete_runs(id, ids).await?;
            crate::print(&serde_json::json!({"deleted": deleted}))
        }
    }
}

impl Backend {
    pub async fn runs(&self, id: &str) -> anyhow::Result<RunList> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/runs")).await,
            Self::Direct(direct) => direct.runtime().runs(&direct.owner, id).await,
        }
    }
    pub async fn run(&self, id: &str, run: &str) -> anyhow::Result<Run> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/runs/{run}")).await,
            Self::Direct(direct) => direct.runtime().run(&direct.owner, id, run).await,
        }
    }
    pub async fn delete_runs(&self, id: &str, ids: Vec<String>) -> anyhow::Result<u64> {
        let request = RunDelete { ids };
        request.validate()?;
        match self {
            Self::Remote(client) => {
                let value: serde_json::Value = client
                    .post(&format!("/v1/vms/{id}/runs/delete"), &request)
                    .await?;
                Ok(value["deleted"].as_u64().unwrap_or_default())
            }
            Self::Direct(direct) => {
                let deleted = direct
                    .runtime()
                    .delete_runs(&direct.owner, id, &request.ids)
                    .await?;
                direct.record("vm.run.delete", id).await?;
                Ok(deleted)
            }
        }
    }
}
