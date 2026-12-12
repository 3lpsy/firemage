use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_wire::VmSpec;

impl Runtime {
    pub(crate) async fn recover_vm_mounts(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if self.is_mount_restore_pending(&row.id, spec)? {
            self.mount_retries.ensure_due(&row.id)?;
            let result = self
                .mounts_start(row, spec, super::StartMode::Recovery)
                .await;
            match &result {
                Ok(()) => self.mount_retries.clear(&row.id),
                Err(error) => {
                    self.mount_retries.record_failure(&row.id, error);
                }
            }
            return result;
        }
        if self
            .guest_mount_run_identity(row)?
            .is_some_and(|run| run.phase == firemage_mount_types::MountRunPhase::Suspended)
        {
            // No completed pause marker or live-edit journal owns this suspension; fence and abort it.
            anyhow::ensure!(
                self.update_journal(&row.id)?.is_none(),
                "live update still owns suspension"
            );
            self.mount_retries.ensure_due(&row.id)?;
            let abort = async {
                tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    self.mounts_abort_owned(row, spec),
                )
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result)
            };
            let result = super::logged::logged(&row.id, "abort orphaned suspension", abort).await;
            match &result {
                Ok(()) => self.mount_retries.clear(&row.id),
                Err(error) => {
                    self.mount_retries.record_failure(&row.id, error);
                }
            }
            result?;
        }
        if spec.mounts.is_empty() {
            return Ok(());
        }
        self.queue_vm_mount_recovery(row, spec).await
    }

    pub async fn shutdown_mount_workers(&self) -> anyhow::Result<()> {
        self.shutdown_mount_supervisors().await?;
        self.mount_streams.lock().await.clear();
        self.mount_leases.lock_for_cleanup().clear();
        self.mount_worker_cancellations.lock_for_cleanup().clear();
        let workers = std::mem::take(&mut *self.mount_workers.lock().await);
        let stopped = crate::spawn_blocking_operation(move || {
            let mut failure = None;
            for worker in workers.into_values() {
                let result = worker
                    .lock()
                    .map_err(|_| anyhow::anyhow!("mount worker lock failed"))
                    .and_then(|mut handle| handle.shutdown().map_err(Into::into));
                if let Err(error) = result {
                    failure.get_or_insert(error);
                }
            }
            failure.map_or(Ok(()), Err)
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result);
        let drained = self.shutdown_mount_storage_brokers().await;
        stopped.and(drained)
    }

    /// A previous direct supervisor is gone. Stop its VMM before admitting a new command.
    pub async fn stop_orphaned_mounts(&self) -> anyhow::Result<()> {
        for row in firemage_queries::vms(&self.db, None).await? {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.mounts.is_empty()
                || !matches!(
                    row.state.as_str(),
                    "running" | "paused" | "starting" | "unknown" | "stopping"
                )
            {
                continue;
            }
            let _guard = self.lock(&row.id).await;
            if self.children.lock().await.contains_key(&row.id) {
                continue;
            }
            if row.state == "stopping" {
                self.recover_stopping(row).await?;
                continue;
            }
            match self.stop_process(&row).await {
                Ok(()) => {
                    self.unregister_egress(&row.id).await;
                    if spec.network.is_some() {
                        self.netmon().teardown_network(&row.id).await?;
                    }
                    self.cleanup_cgroup(&row).await?;
                    self.set_state(
                        row,
                        "failed",
                        Some(
                            "previous direct supervisor exited; mount synchronization stopped"
                                .into(),
                        ),
                        None,
                    )
                    .await?;
                }
                Err(error) => {
                    let pid = row.pid;
                    self.set_state(
                        row,
                        "unknown",
                        Some(format!(
                            "mount supervisor is gone and VMM cleanup failed: {error}"
                        )),
                        pid,
                    )
                    .await?;
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}
