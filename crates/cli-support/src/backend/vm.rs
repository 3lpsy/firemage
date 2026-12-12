use crate::backend::Backend;
use firemage_wire::{
    LaunchPlan, LogPage, LogStream, Vm, VmAction, VmConfigExport, VmConfigImport, VmSpec,
};
use serde_json::json;

impl Backend {
    pub async fn vms(&self) -> anyhow::Result<Vec<Vm>> {
        match self {
            Self::Remote(client) => client.get("/v1/vms").await,
            Self::Direct(direct) => {
                firemage_queries::vms(&direct.runtime().db, Some(&direct.owner))
                    .await?
                    .into_iter()
                    .map(|row| direct.runtime().view_current(row))
                    .collect()
            }
        }
    }
    pub async fn vm(&self, id: &str) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}")).await,
            Self::Direct(direct) => direct
                .runtime()
                .view_current(firemage_queries::vm(&direct.runtime().db, &direct.owner, id).await?),
        }
    }
    pub async fn define(&self, spec: VmSpec) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => client.post("/v1/vms", &spec).await,
            Self::Direct(direct) => {
                let vm = direct.runtime().define(&direct.owner, spec).await?;
                direct.record("vm.create", &vm.id).await?;
                Ok(vm)
            }
        }
    }
    pub async fn update(&self, id: &str, spec: VmSpec) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/vms/{id}"), Some(&spec))
                    .await
            }
            Self::Direct(direct) => {
                let vm = direct.runtime().update(&direct.owner, id, spec).await?;
                direct.record("vm.update", id).await?;
                Ok(vm)
            }
        }
    }
    pub async fn delete_vm(&self, id: &str, delete_snapshots: bool) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => {
                let query = if delete_snapshots {
                    "?delete_snapshots=true"
                } else {
                    ""
                };
                client.delete(&format!("/v1/vms/{id}{query}")).await?;
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_with_snapshots(&direct.owner, id, delete_snapshots)
                    .await?;
                direct.record("vm.delete", id).await?;
            }
        }
        Ok(())
    }
    pub async fn duplicate_vm(&self, id: &str, name: &str) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => {
                client
                    .post(&format!("/v1/vms/{id}/duplicate"), &json!({"name": name}))
                    .await
            }
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .duplicate_vm(&direct.owner, id, name)
                    .await?;
                direct.record("vm.duplicate", &vm.id).await?;
                Ok(vm)
            }
        }
    }
    /// A document's guest address is kept (and must be free), the way `apply` treats it.
    pub async fn import_vm(&self, toml: String, name: Option<String>) -> anyhow::Result<Vm> {
        let input = VmConfigImport {
            toml,
            name,
            keep_address: true,
            rebuild: false,
        };
        match self {
            Self::Remote(client) => client.post("/v1/vm-config/import", &input).await,
            Self::Direct(direct) => {
                // Direct trusts local disk paths, gated by local_asset_roots, like `apply`.
                let doc = firemage_runtime::parse_vm_config(&input.toml)?;
                let options = firemage_runtime::ImportOptions {
                    allow_local: true,
                    keep_address: true,
                    rebuild: false,
                };
                let vm = direct
                    .runtime()
                    .import_vm_document(&direct.owner, doc, input.name, None, options)
                    .await?;
                direct.record("vm.import", &vm.id).await?;
                Ok(vm)
            }
        }
    }
    /// Replaces an existing VM from a portable document, keeping its id and guest address.
    pub async fn import_vm_over(
        &self,
        id: &str,
        toml: String,
        rebuild: bool,
    ) -> anyhow::Result<Vm> {
        let input = VmConfigImport {
            toml,
            name: None,
            keep_address: true,
            rebuild,
        };
        match self {
            Self::Remote(client) => {
                client
                    .request("PUT", &format!("/v1/vms/{id}/config"), Some(&input))
                    .await
            }
            Self::Direct(direct) => {
                let doc = firemage_runtime::parse_vm_config(&input.toml)?;
                let options = firemage_runtime::ImportOptions {
                    allow_local: true,
                    keep_address: true,
                    rebuild,
                };
                let vm = direct
                    .runtime()
                    .import_vm_document(&direct.owner, doc, None, Some(id), options)
                    .await?;
                direct.record("vm.import-config", &vm.id).await?;
                Ok(vm)
            }
        }
    }
    pub async fn export_vm(&self, id: &str) -> anyhow::Result<String> {
        match self {
            Self::Remote(client) => Ok(client
                .get::<VmConfigExport>(&format!("/v1/vms/{id}/config"))
                .await?
                .toml),
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .export_vm_config(&direct.owner, id, true)
                    .await
            }
        }
    }
    /// Lifecycle actions. Direct only reaches a VMM from the foreground `vm start`, so it
    /// accepts `stop` (orphans) and `refresh` here.
    pub async fn action(&self, id: &str, action: VmAction) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(client) => client.post(&format!("/v1/vms/{id}/actions"), &action).await,
            Self::Direct(direct) => {
                anyhow::ensure!(
                    matches!(action, VmAction::Stop | VmAction::Refresh),
                    "vm {} needs a running server; direct mode runs VMs with `vm start` in the foreground",
                    action.label()
                );
                let label = action.label();
                let vm = direct.runtime().action(&direct.owner, id, action).await?;
                direct.record(&format!("vm.{label}"), id).await?;
                Ok(vm)
            }
        }
    }
    pub async fn launch_plan(&self, id: &str) -> anyhow::Result<LaunchPlan> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/launch-plan")).await,
            Self::Direct(direct) => direct.runtime().launch_plan(&direct.owner, id).await,
        }
    }
    pub async fn read_log(
        &self,
        id: &str,
        run: Option<&str>,
        stream: Option<LogStream>,
        offset: Option<u64>,
        segment: Option<u64>,
    ) -> anyhow::Result<LogPage> {
        match self {
            Self::Remote(client) => {
                let mut url = reqwest::Url::parse("http://localhost/")?;
                url.set_path(&format!("/v1/vms/{id}/logs"));
                {
                    let mut pairs = url.query_pairs_mut();
                    if let Some(run) = run {
                        pairs.append_pair("run", run);
                    }
                    if let Some(stream) = stream {
                        pairs.append_pair(
                            "stream",
                            serde_json::to_value(stream)?.as_str().unwrap_or_default(),
                        );
                    }
                    if let Some(offset) = offset {
                        pairs.append_pair("offset", &offset.to_string());
                    }
                    if let Some(segment) = segment {
                        pairs.append_pair("segment", &segment.to_string());
                    }
                }
                let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
                client.get(&format!("/v1/vms/{id}/logs{query}")).await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .read_log(&direct.owner, id, run, stream, offset, segment)
                    .await
            }
        }
    }
}
