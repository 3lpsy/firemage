use anyhow::Context;
use firemage_queries::DatabaseConnection;
use firemage_wire::{Vm, VmSpec, VmState};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use tokio::{
    process::Child,
    sync::{Mutex, OnceCell},
};

#[derive(Clone)]
pub struct Runtime {
    pub db: DatabaseConnection,
    pub config: firemage_config::Server,
    pub(crate) children: Arc<Mutex<HashMap<String, Child>>>,
    pub(crate) secrets: Arc<OnceCell<firemage_secrets::Vault>>,
    pub(crate) egress: Arc<OnceCell<firemage_egress_proxy::EgressManager>>,
    pub(crate) captures: crate::netmon::Captures,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}
impl Runtime {
    pub fn new(db: DatabaseConnection, config: firemage_config::Server) -> Self {
        Self {
            db,
            config,
            children: Default::default(),
            locks: Default::default(),
            secrets: Default::default(),
            egress: Default::default(),
            captures: Default::default(),
        }
    }
    pub async fn lock(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            self.locks
                .lock()
                .await
                .entry(id.into())
                .or_default()
                .clone()
        };
        lock.lock_owned().await
    }
    pub fn directory(&self, id: &str) -> PathBuf {
        self.config.data_dir().join("vms").join(id)
    }
    pub async fn define(&self, owner: &str, mut spec: VmSpec) -> anyhow::Result<Vm> {
        let _catalog = self.lock("egress-catalog").await;
        let _asset_guard = self.lock("file-assets").await;
        let _kernel_guard = self.lock("kernels").await;
        self.normalize_kernel(&mut spec)?;
        self.ensure_isolation_policy(&spec)?;
        self.ensure_shell_socket_fits(&spec)?;
        let _network_guard = self.lock("networks").await;
        self.normalize_network(owner, &mut spec).await?;
        self.validate_dependencies(owner, &spec).await?;
        if let Some(net) = &spec.network {
            self.ensure_network_address_available(owner, net, None)
                .await?;
        }
        let socket = if let Some(socket) = &spec.socket {
            anyhow::ensure!(
                socket.is_absolute(),
                "Firecracker socket path must be absolute"
            );
            tokio::fs::canonicalize(socket)
                .await
                .context("attached socket must exist")?
        } else {
            let data_dir = self.config.data_dir();
            crate::ensure_socket_path_fits(&data_dir)?;
            crate::socket_path(&data_dir)
        };
        anyhow::ensure!(
            socket.as_os_str().len() < 108,
            "Unix socket path exceeds Linux limit"
        );
        self.normalize_egress(owner, &mut spec).await?;
        spec.normalize_kind();
        let row = firemage_queries::insert_vm(
            &self.db,
            owner,
            &spec.name,
            serde_json::to_string(&spec)?,
            socket.to_str().context("invalid socket path")?.into(),
        )
        .await?;
        view(row)
    }
    pub async fn delete(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        self.delete_with_snapshots(owner, id, false).await
    }
    pub async fn delete_with_snapshots(
        &self,
        owner: &str,
        id: &str,
        snapshots: bool,
    ) -> anyhow::Result<()> {
        let _catalog = self.lock("egress-catalog").await;
        let _guard = self.lock(id).await;
        let row = self
            .refresh(firemage_queries::vm(&self.db, owner, id).await?)
            .await?;
        anyhow::ensure!(
            matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                && !self.children.lock().await.contains_key(id),
            "stop VM before deleting it"
        );
        self.ensure_stopped_process(&row).await?;
        self.unregister_egress(id).await;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.network.is_some() {
            let _ = self.teardown_network(id).await;
        }
        self.cleanup_cgroup(&row).await?;
        if self.jail_root(&row).exists() {
            tokio::fs::remove_dir_all(self.jail_root(&row)).await?;
        }
        let _ =
            tokio::fs::remove_file(self.config.data_dir().join("jailer-identities").join(id)).await;
        if self.directory(id).exists() {
            tokio::fs::remove_dir_all(self.directory(id)).await?;
        }
        if spec.socket.is_none() {
            let _ = tokio::fs::remove_file(&row.socket).await;
        }
        if snapshots {
            self.delete_vm_snapshots(owner, id).await?;
        }
        firemage_queries::delete_vm_runs(&self.db, owner, id).await?;
        firemage_queries::delete_vm_events(&self.db, owner, id).await?;
        firemage_queries::delete_vm(&self.db, owner, id).await?;
        let _ = std::fs::remove_file(self.egress_pending(id));
        Ok(())
    }
}
pub fn view(row: firemage_orm::vms::Model) -> anyhow::Result<Vm> {
    Ok(Vm {
        id: row.id,
        owner_id: row.owner_id,
        spec: serde_json::from_str(&row.spec)?,
        state: serde_json::from_value(serde_json::Value::String(row.state))
            .unwrap_or(VmState::Unknown),
        error: row.error,
    })
}
