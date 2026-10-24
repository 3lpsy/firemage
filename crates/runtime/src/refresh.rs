#[path = "refresh/process_state.rs"]
mod process_state;
#[path = "refresh/shutdown.rs"]
mod shutdown;
use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    pub async fn refresh(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        self.refresh_inner(row, true, false).await
    }

    /// Periodic observation may reuse admission of the unchanged live process; actions cannot.
    pub async fn refresh_observed(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        self.refresh_inner(row, true, true).await
    }

    pub(crate) async fn refresh_for_edit(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        self.refresh_inner(row, false, false).await
    }

    /// True when `row` has no VMM; callers refresh it first and hold the VM lock.
    pub(crate) async fn is_vm_stopped(&self, row: &firemage_orm::vms::Model) -> bool {
        matches!(row.state.as_str(), "defined" | "stopped" | "failed")
            && !self.children.lock().await.contains_key(&row.id)
    }

    async fn refresh_inner(
        &self,
        mut row: firemage_orm::vms::Model,
        recover_mounts: bool,
        periodic: bool,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        if row.state == "stopping" {
            return self.recover_stopping(row).await;
        }
        if row.state == "starting" || self.is_start_pending(&row).await? {
            return self.record_interrupted_start(row).await;
        }
        if matches!(row.state.as_str(), "failed" | "defined" | "stopped")
            && self.ensure_stopped_process(&row).await.is_ok()
        {
            self.forget_network_receipt(&row.id).await;
            if row.state == "defined" {
                return Ok(row);
            }
            if row.state == "failed" {
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                if spec.network.is_some()
                    && let Err(error) = self.teardown_network(&row.id).await
                {
                    let message = format!(
                        "{}; network cleanup incomplete: {error:#}",
                        row.error.as_deref().unwrap_or("VM failed")
                    );
                    return self.set_state(row, "failed", Some(message), None).await;
                }
                return Ok(row);
            }
            return self.record_stopped(row).await;
        }
        // Rotation runs before the state check so a VMM that just exited leaves a capped log.
        self.rotate_serial_log(&row).await;
        let state = match firemage_firecracker::Firecracker::new(std::path::Path::new(&row.socket))?
            .state()
            .await
        {
            Ok(state) => {
                let spec: VmSpec = serde_json::from_str(&row.spec)?;
                if spec.security.mode == firemage_wire::IsolationMode::Jailed
                    && let Err(error) = self.ensure_jail_process(&row, state != "Not started").await
                {
                    if self.is_process_stopped(&row).await? {
                        return self.record_stopped(row).await;
                    }
                    tracing::error!(vm = %row.id, error = %format_args!("{error:#}"), "vm isolation check failed");
                    self.services_vm_stopped(&row.id).await;
                    if let Err(error) =
                        firemage_network::suspend(&self.network_routing()?, &row.id).await
                    {
                        tracing::warn!(vm = %row.id, error = %format_args!("{error:#}"), "network suspend failed");
                    }
                    let pid = row.pid;
                    let row = self.set_state(row, "unknown", Some(format!("VM isolation verification failed: {error}; stop and restart after correcting host configuration")), pid).await?;
                    let _ = self.services_vm_started(&row).await;
                    return Ok(row);
                }
                if row.pid.is_none()
                    && spec.socket.is_none()
                    && let Ok((pid, start)) = crate::process::from_socket(&row.socket).await
                {
                    firemage_queries::set_process(&self.db, &row.id, pid, start.clone()).await?;
                    tracing::info!(vm = %row.id, pid, "vmm adopted");
                    row.pid = Some(pid);
                    row.process_start = Some(start);
                }
                match state.as_str() {
                    "Running" => "running",
                    "Paused" => "paused",
                    "Not started" => "ready",
                    _ => "unknown",
                }
            }
            Err(_) => {
                if self.is_process_stopped(&row).await? {
                    "stopped"
                } else {
                    "unknown"
                }
            }
        };
        if state == "stopped" {
            return self.record_stopped(row).await;
        }
        if matches!(state, "running" | "paused" | "ready") {
            let mut observed = row.clone();
            observed.state = state.into();
            let admission = if periodic
                && row.state == state
                && self.is_network_receipt_current(&observed).await?
            {
                Ok(())
            } else {
                self.ensure_recovered_network_identity(&observed).await
            };
            if let Err(error) = admission {
                self.quarantine_network(&observed, &error).await?;
                return firemage_queries::vm(&self.db, &row.owner_id, &row.id).await;
            }
        }
        if self.update_journal(&row.id)?.is_some()
            && let Err(error) = self.recover_live_update(&row).await
        {
            let pid = row.pid;
            return self
                .set_state(
                    row,
                    state,
                    Some(format!(
                        "Live update incomplete: {error}. Refresh to retry or Stop the VM."
                    )),
                    pid,
                )
                .await;
        }
        if state == "running" && recover_mounts {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if let Err(error) = self.recover_vm_mounts(&row, &spec).await {
                let pid = row.pid;
                return self
                    .set_state(
                        row,
                        "running",
                        Some(format!("mount synchronization disconnected: {error}")),
                        pid,
                    )
                    .await;
            }
        }
        if state == "unknown"
            && recover_mounts
            && let Err(error) = self.recover_shutdown_mounts(&row).await
        {
            tracing::warn!(vm = %row.id, error = %format_args!("{error:#}"), "shutdown mount recovery unavailable");
        }
        let pid = row.pid;
        let mount_recovered = state == "running"
            && recover_mounts
            && row
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("mount synchronization disconnected:"));
        let error =
            if !mount_recovered && (row.state == state || self.is_egress_recovery_pending(&row)) {
                row.error.clone()
            } else {
                None
            };
        let changed = row.state != state;
        if changed && state != "running" {
            self.services_vm_stopped(&row.id).await;
        }
        let row = self.set_state(row, state, error, pid).await?;
        if changed {
            let _ = self.services_vm_started(&row).await;
        }
        Ok(row)
    }
}

#[cfg(test)]
#[path = "tests/refresh_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/interrupted_start_tests.rs"]
mod interrupted_start_tests;
