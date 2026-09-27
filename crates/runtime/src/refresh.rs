use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    pub async fn refresh(
        &self,
        mut row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        if row.state == "failed"
            || (row.state == "defined" && !std::path::Path::new(&row.socket).exists())
        {
            return Ok(row);
        }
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
                    let _ = firemage_network::suspend(&row.id).await;
                    let pid = row.pid;
                    return self.set_state(row, "unknown", Some(format!("VM isolation verification failed: {error}; stop and restart after correcting host configuration")), pid).await;
                }
                if row.pid.is_none()
                    && spec.socket.is_none()
                    && let Ok((pid, start)) = crate::process::from_socket(&row.socket).await
                {
                    firemage_queries::set_process(&self.db, &row.id, pid, start.clone()).await?;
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
                if self.is_process_stopped(&row).await?
                    || row.state == "stopped"
                    || (row.state == "starting" && self.is_process_unrecorded(&row).await?)
                {
                    "stopped"
                } else {
                    "unknown"
                }
            }
        };
        if state == "stopped" {
            return self.record_stopped(row).await;
        }
        let pid = row.pid;
        let error = if row.state == state {
            row.error.clone()
        } else {
            None
        };
        self.set_state(row, state, error, pid).await
    }

    async fn is_process_stopped(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<bool> {
        let mut children = self.children.lock().await;
        if let Some(child) = children.get_mut(&row.id) {
            if child.try_wait()?.is_some() {
                children.remove(&row.id);
                return Ok(true);
            }
            return Ok(false);
        }
        Ok(row
            .pid
            .zip(row.process_start.as_deref())
            .is_some_and(|(pid, start)| !crate::process::is_alive(pid, start)))
    }

    /// A managed VM with no child and no recorded pid: a start interrupted before the VMM was
    /// recorded left nothing to observe. Other states keep `unknown`, which Stop resolves.
    async fn is_process_unrecorded(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<bool> {
        if row.pid.is_some() || self.children.lock().await.contains_key(&row.id) {
            return Ok(false);
        }
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        Ok(spec.socket.is_none())
    }

    /// Finalizes a dead VM: `starting` becomes `failed` (the start never completed), every
    /// other state `stopped`.
    async fn record_stopped(
        &self,
        row: firemage_orm::vms::Model,
    ) -> anyhow::Result<firemage_orm::vms::Model> {
        let interrupted = row.state == "starting";
        let mut error = if row.state == "stopped" {
            row.error.clone()
        } else if interrupted {
            Some("start did not complete: the VMM process is gone".into())
        } else {
            None
        };
        if row.state != "stopped" {
            self.unregister_egress(&row.id).await;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            if spec.network.is_some() {
                let _ = self.teardown_network(&row.id).await;
            }
            // A guest that exited on its own still owns its cgroup; release it like Stop does.
            if let Err(cleanup) = self.cleanup_cgroup(&row).await {
                error = Some(format!("cgroup cleanup failed: {cleanup:#}"));
            }
        }
        let state = if interrupted { "failed" } else { "stopped" };
        self.set_state(row, state, error, None).await
    }
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
