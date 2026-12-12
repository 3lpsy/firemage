use crate::backend::Backend;
use firemage_wire::{Run, RunDelete, RunList};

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
