use super::manager::{Worker, call, call_client};
use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_mount_types::{MountDefinition, MountSource};
use firemage_mount_worker::{WorkerConfig, WorkerHandle};
use std::sync::{Arc, Mutex};
struct CancelLaunch(firemage_mount_worker::LaunchControl);
impl Drop for CancelLaunch {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
impl Runtime {
    pub(super) async fn ensure_mount_worker_locked(
        &self,
        owner: &str,
        id: &str,
        write: bool,
    ) -> anyhow::Result<Worker> {
        self.ensure_mount_worker_guarded(
            owner,
            id,
            write,
            tokio_util::sync::CancellationToken::new(),
            tokio::time::Instant::now() + std::time::Duration::from_secs(90),
        )
        .await
    }
    pub(super) async fn ensure_mount_worker_guarded(
        &self,
        owner: &str,
        id: &str,
        write: bool,
        cancelled: tokio_util::sync::CancellationToken,
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<Worker> {
        anyhow::ensure!(!cancelled.is_cancelled(), "mount worker setup cancelled");
        self.ensure_mount_catalog_ready(id)?;
        self.ensure_mount_access_current(owner, id)?;
        let row = firemage_queries::mount_for_use(&self.db, owner, id, write).await?;
        let mut definition: MountDefinition = serde_json::from_str(&row.spec)?;
        let runtime = self.clone();
        let source_owner = row.owner_id.clone();
        let handle = tokio::runtime::Handle::current();
        let (definition, identity) = self
            .mount_metadata_read(cancelled.clone(), deadline, move || {
                let identity = handle
                    .block_on(runtime.validate_mount_source(&source_owner, &mut definition))?;
                Ok((definition, identity))
            })
            .await?;
        firemage_errors::ensure_state!(
            identity == row.source_identity,
            "mount root identity changed; explicit rebind is required"
        );
        let existing = self.mount_workers.lock().await.get(id).cloned();
        if let Some(worker) = existing {
            if call(worker.clone(), |handle| handle.is_alive()).await? {
                let status = call_client(worker.clone(), |client| client.status()).await;
                if let Ok(status) = &status
                    && let Err(error) = self.record_mount_diagnostics(id, status).await
                {
                    let vm = self.mount_vm_field(id).await;
                    tracing::warn!(mount = id, vm, %error, "mount diagnostics persistence failed");
                }
                if is_worker_reusable(&definition.source, status.as_ref().ok()) {
                    return Ok(worker);
                }
                let vm = self.mount_vm_field(id).await;
                tracing::warn!(
                    mount = id,
                    vm,
                    log_source = "mount",
                    "restarting unhealthy mount worker"
                );
            }
            drop(worker);
            self.discard_dead_mount_worker(id).await?;
        }
        let workers = self.mount_workers.lock().await;
        let _reservation = super::admission::Reservation::reserve(
            self.mount_worker_reservations.clone(),
            id,
            workers.len(),
            self.config.mount_policy().mount_limit(),
        )?;
        drop(workers);
        let local_root = match &definition.source {
            MountSource::Local { path } => Some(path.into()),
            _ => None,
        };
        let local_identity = if local_root.is_some() {
            let parts = identity.split(':').collect::<Vec<_>>();
            anyhow::ensure!(
                parts.len() == 3 && parts[0] == "local",
                "invalid pinned mount identity"
            );
            Some((parts[1].parse()?, parts[2].parse()?))
        } else {
            None
        };
        let config = WorkerConfig {
            pending_ignores: self.pending_ignore_patterns(id)?,
            definition: definition.clone(),
            state_dir: self.config.data_dir().join("mount-state").join(id),
            local_root,
            local_identity,
            address_space_mib: self.config.mount_policy().worker_address_space_mib(),
        };
        let audit = self.config.mount_policy().audit_interval();
        self.refresh_mount_worker_logs(id).await?;
        let control = firemage_mount_worker::LaunchControl::new(deadline.into_std());
        let _cancel_launch = CancelLaunch(control.clone());
        let (handle, _reservation) = self
            .mount_metadata_read(cancelled.clone(), deadline, move || {
                let handle = WorkerHandle::spawn_cancellable(config, control, audit)?;
                Ok((handle, _reservation))
            })
            .await?;
        anyhow::ensure!(!cancelled.is_cancelled(), "mount worker setup cancelled");
        self.finish_ignore_transitions(id)?;
        let cancellation = handle.cancellation()?;
        let worker = Arc::new(Mutex::new(handle));
        self.mount_worker_cancellations
            .lock_checked("mount worker cancellations")?
            .insert(
                id.into(),
                super::cancellation::Control {
                    cancellation,
                    worker: Arc::downgrade(&worker),
                },
            );
        // Baselines of VMs that no longer attach this mount are dropped at each start.
        let live = firemage_queries::mount_references(&self.db, id)
            .await?
            .into_iter()
            .map(|reference| reference.vm_id)
            .collect();
        call_client(worker.clone(), move |client| client.retain(live)).await?;
        let mut workers = self.mount_workers.lock().await;
        anyhow::ensure!(
            !cancelled.is_cancelled() && tokio::time::Instant::now() < deadline,
            "mount worker setup cancelled or timed out"
        );
        workers.insert(id.into(), worker.clone());
        Ok(worker)
    }

    /// A late blocking constructor remains unpublished and drops its child after cancellation.
    pub(crate) async fn ensure_mount_worker_client_cancelled(
        &self,
        owner: &str,
        id: &str,
        write: bool,
        cancelled: tokio_util::sync::CancellationToken,
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<firemage_mount_worker::WorkerClient> {
        let lock_id = format!("mount-config:{id}");
        let setup = async {
            let _configuration = self.lock(&lock_id).await;
            let worker = self
                .ensure_mount_worker_guarded(owner, id, write, cancelled.clone(), deadline)
                .await?;
            anyhow::ensure!(!cancelled.is_cancelled(), "mount worker setup cancelled");
            call(worker, |handle| handle.client()).await
        };
        tokio::select! {
            _ = cancelled.cancelled() => anyhow::bail!("mount worker setup cancelled"),
            result = tokio::time::timeout_at(deadline, setup) => result?,
        }
    }
}

fn is_worker_reusable(
    source: &MountSource,
    status: Option<&firemage_mount_worker::WorkerStatus>,
) -> bool {
    status.is_some_and(|status| {
        !matches!(source, MountSource::Local { .. })
            || (status.source_connected && !status.source_failed)
    })
}

#[cfg(test)]
mod tests;
