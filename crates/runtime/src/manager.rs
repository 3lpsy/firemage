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
    pub(crate) operations: crate::OperationGate,
    pub db: DatabaseConnection,
    pub(crate) local_resource_actor: Option<crate::HardwareActor>,
    pub(crate) credential_runtime: crate::credential_runtime::Credentials,
    #[cfg(test)]
    pub(crate) routing_admission_fixture: bool,
    #[cfg(test)]
    pub(crate) snapshot_commit_sync_failure: Arc<std::sync::atomic::AtomicBool>,
    pub config: firemage_config::Server,
    pub(crate) children: Arc<Mutex<HashMap<String, Child>>>,
    pub(crate) secrets: Arc<OnceCell<firemage_secrets::Vault>>,
    pub(crate) egress: Arc<OnceCell<firemage_egress_proxy::EgressManager>>,
    pub(crate) kernel_inventory: crate::kernel_inventory::Inventory,
    pub(crate) oci_cache: Arc<OnceCell<firemage_oci::Cache>>,
    pub(crate) captures: crate::netmon::Captures,
    pub(crate) mount_storage_brokers: crate::mounts::StorageBrokers,
    pub(crate) mount_workers: crate::mounts::Workers,
    pub(crate) mount_supervisors: crate::mounts::Supervisors,
    pub(crate) mount_setup_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) mount_start_tokens: crate::mounts::StartTokens,
    pub(crate) mount_worker_reservations: crate::mounts::Reservations,
    pub(crate) services: crate::svcmap::Services,
    pub(crate) hardware: crate::hardware::Hardware,
    pub(crate) mount_streams: Arc<Mutex<HashMap<String, Vec<String>>>>,
    pub(crate) mount_retries: crate::mounts::Retries,
    pub(crate) mount_worker_cancellations: crate::mounts::Cancellations,
    pub(crate) live_mount_deadlines: Arc<std::sync::Mutex<HashMap<String, tokio::time::Instant>>>,
    pub(crate) live_mounts: Arc<std::sync::Mutex<HashMap<String, Vec<String>>>>,
    pub(crate) mount_leases: crate::mounts::Leases,
    pub(crate) live_updates: crate::edit::Updates,
    pub(crate) stop_admissions: crate::edit::StopAdmissions,
    pub(crate) shell_connections: crate::shell_connection::Connections,
    pub(crate) network_receipts:
        Arc<Mutex<HashMap<String, crate::network_recovery::NetworkReceipt>>>,
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}
impl Runtime {
    pub fn new(db: DatabaseConnection, config: firemage_config::Server) -> Self {
        Self {
            operations: Default::default(),
            db,
            local_resource_actor: None,
            credential_runtime: Default::default(),
            config,
            #[cfg(test)]
            routing_admission_fixture: false,
            #[cfg(test)]
            snapshot_commit_sync_failure: Default::default(),
            children: Default::default(),
            locks: Default::default(),
            secrets: Default::default(),
            egress: Default::default(),
            oci_cache: Default::default(),
            kernel_inventory: Default::default(),
            captures: Default::default(),
            mount_storage_brokers: Default::default(),
            mount_workers: Default::default(),
            mount_supervisors: Default::default(),
            mount_setup_slots: Arc::new(tokio::sync::Semaphore::new(16)),
            mount_start_tokens: Default::default(),
            mount_worker_reservations: Default::default(),
            mount_streams: Default::default(),
            mount_retries: Default::default(),
            mount_worker_cancellations: Default::default(),
            live_mounts: Default::default(),
            live_mount_deadlines: Default::default(),
            mount_leases: Default::default(),
            live_updates: Default::default(),
            stop_admissions: Default::default(),
            shell_connections: Default::default(),
            network_receipts: Default::default(),
            services: Default::default(),
            hardware: Default::default(),
        }
    }
    pub async fn lock(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.lock_handle(id).await.lock_owned().await
    }
    /// Like `lock`, but `None` while another operation holds `id`.
    pub async fn try_lock(&self, id: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.lock_handle(id).await.try_lock_owned().ok()
    }
    async fn lock_handle(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().await;
        // Reclaim idle IDs before growing the table. Guards and queued acquisitions keep an Arc.
        // At capacity, repeated cleanup costs stay amortized even when every lock is active.
        if !locks.contains_key(id) && locks.len() >= 1024 && locks.len() == locks.capacity() {
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        locks.entry(id.into()).or_default().clone()
    }
    pub fn directory(&self, id: &str) -> PathBuf {
        self.config.data_dir().join("vms").join(id)
    }
    pub async fn define(&self, owner: &str, mut spec: VmSpec) -> anyhow::Result<Vm> {
        firemage_wire::ensure_alias("VM name", &spec.name)?;
        let _credentials = self.lock("managed-identities").await;
        let _catalog = self.lock("egress-catalog").await;
        let _asset_guard = self.lock("file-assets").await;
        let _kernel_guard = self.lock("kernels").await;
        self.normalize_kernel(&mut spec)?;
        self.ensure_isolation_policy(&spec)?;
        self.ensure_shell_socket_fits(&spec)?;
        let _network_guard = self.lock("networks").await;
        self.normalize_network(owner, &mut spec).await?;
        self.assign_network_identity(owner, &mut spec, None, None)
            .await?;
        self.validate_dependencies(owner, &spec).await?;
        self.ensure_userdata_asset_locked(owner, &spec).await?;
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
        spec.ensure_drive_ids(None)?;
        self.normalize_egress(owner, &mut spec, None).await?;
        spec.normalize_kind();
        crate::file_assets::normalize_attachment_ids(&mut spec, None)?;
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
        let _credentials = self.lock("managed-identities").await;
        let _catalog = self.lock("egress-catalog").await;
        let _guard = self.lock(id).await;
        let row = self
            .refresh(firemage_queries::vm(&self.db, owner, id).await?)
            .await?;
        anyhow::ensure!(self.is_vm_stopped(&row).await, "stop VM before deleting it");
        self.ensure_stopped_process(&row).await?;
        self.credentials_vm_stopped(id).await;
        self.stop_hardware_vm(id).await?;
        self.unregister_egress(id).await;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.network.is_some() {
            self.teardown_network(id).await?;
        }
        self.cleanup_cgroup(&row).await?;
        if snapshots {
            self.delete_vm_snapshots(owner, id).await?;
        }
        // Rows go first in one transaction; a file failure after it leaves no dangling VM.
        firemage_queries::delete_vm_identity_bindings(&self.db, owner, id).await?;
        firemage_queries::delete_vm(&self.db, owner, id).await?;
        tracing::info!(vm = id, owner, "vm deleted");
        self.forget_hardware_counts(id).await;
        let mut leftovers = Vec::new();
        if let Err(error) = self.delete_vm_mount_diagnostics(id, &spec.mounts).await {
            leftovers.push(format!("mount diagnostics: {error:#}"));
        }
        let mut directories = vec![self.jail_root(&row), self.directory(id)];
        if spec.socket.is_none() {
            directories.push(self.compact_guest_directory(id));
        }
        for directory in directories {
            if directory.exists()
                && let Err(error) = tokio::fs::remove_dir_all(&directory).await
            {
                leftovers.push(format!("{}: {error}", directory.display()));
            }
        }
        if spec.socket.is_none() {
            let _ = tokio::fs::remove_file(&row.socket).await;
        }
        let _ = std::fs::remove_file(self.egress_pending(id));
        // Released last, and only once no file it owns remains: a new VM must not inherit it.
        if leftovers.is_empty() {
            let identity = self.config.data_dir().join("jailer-identities").join(id);
            let _ = tokio::fs::remove_file(identity).await;
        }
        if !leftovers.is_empty() {
            tracing::warn!(
                vm = id,
                count = leftovers.len(),
                "deleted vm left files behind"
            );
        }
        anyhow::ensure!(
            leftovers.is_empty(),
            "VM deleted, but its files remain: {}",
            leftovers.join("; ")
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/manager_tests.rs"]
mod tests;
pub fn view(row: firemage_orm::vms::Model) -> anyhow::Result<Vm> {
    let spec = serde_json::from_str(&row.spec)?;
    let spec_revision = firemage_wire::vm_spec_revision(&spec)?;
    Ok(Vm {
        started_run_id: None,
        stop_operation: None,
        shutdown_operation: None,
        id: row.id,
        owner_id: row.owner_id,
        spec,
        spec_revision,
        state: serde_json::from_value(serde_json::Value::String(row.state))
            .unwrap_or(VmState::Unknown),
        error: row.error,
    })
}
