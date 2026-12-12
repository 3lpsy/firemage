use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_wire::VmSpec;

impl Runtime {
    /// Kills the VMM (child, recorded pid, or socket peer) after detaching its mounts.
    pub(crate) async fn stop_process(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        self.stop_mount_supervisor(&row.id).await?;
        self.mounts_detach(&row.id).await;
        self.mount_retries.clear(&row.id);
        self.stop_vmm(row).await?;
        self.reap_stopped_mount_workers(row).await;
        Ok(())
    }

    async fn stop_vmm(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let child = self.children.lock().await.remove(&row.id);
        if let Some(mut child) = child {
            let stopped = async {
                child.start_kill()?;
                tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
                    .await
                    .expected(
                        firemage_errors::Kind::Upstream,
                        "VMM did not exit within five seconds",
                    )??;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = stopped {
                tracing::warn!(vm = %row.id, pid = child.id(), error = %format_args!("{error:#}"), "vmm did not stop");
                self.children.lock().await.insert(row.id.clone(), child);
                return Err(error);
            }
            tracing::info!(vm = %row.id, "vmm stopped");
        } else {
            if row.pid.is_none() && spec.socket.is_none() {
                match tokio::net::UnixStream::connect(&row.socket).await {
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                        ) =>
                    {
                        match tokio::fs::remove_file(&row.socket).await {
                            Ok(()) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error.into()),
                        }
                        return Ok(());
                    }
                    Err(error) => return Err(error.into()),
                    Ok(_) => {
                        let (pid, start) =
                            firemage_runtime_process::from_socket(&row.socket).await?;
                        if spec.security.mode == firemage_wire::IsolationMode::Jailed {
                            self.ensure_jail_process(row, false).await?;
                        }
                        firemage_runtime_process::stop(pid, start).await?;
                        tracing::info!(vm = %row.id, pid, "vmm stopped through its socket peer");
                        return Ok(());
                    }
                }
            }
            let pid = row.pid.expected(
                firemage_errors::Kind::Conflict,
                "attached VM process cannot be force-stopped; use shutdown",
            )?;
            let start = row
                .process_start
                .clone()
                .context("missing process identity")?;
            if firemage_runtime_process::is_alive(pid, &start) {
                firemage_runtime_process::stop(pid, start).await?;
                tracing::info!(vm = %row.id, pid, "vmm stopped");
            }
        }
        Ok(())
    }

    // Idle source cleanup cannot delay VMM termination; one retained task owns unfinished reaping.
    async fn reap_stopped_mount_workers(&self, row: &firemage_orm::vms::Model) {
        let Ok(spec) = serde_json::from_str::<VmSpec>(&row.spec) else {
            return;
        };
        let mut tasks = tokio::task::JoinSet::new();
        for attachment in spec.mounts {
            let (runtime, mount) = (self.clone(), attachment.mount_id);
            tasks.spawn(
                async move { (mount.clone(), runtime.reap_idle_mount_worker(&mount).await) },
            );
        }
        let settled = async {
            while let Some(result) = tasks.join_next().await {
                match result {
                    Ok((mount, Err(error))) => {
                        tracing::warn!(vm=%row.id,%mount,%error,"stopped mount worker cleanup failed")
                    }
                    Err(error) => {
                        tracing::warn!(vm=%row.id,%error,"stopped mount worker cleanup task failed")
                    }
                    _ => {}
                }
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(5), settled)
            .await
            .is_err()
        {
            tracing::warn!(vm=%row.id,"idle mount cleanup continues after verified VMM termination");
            let vm = row.id.clone();
            crate::spawn_operation(async move {
                while let Some(result) = tasks.join_next().await {
                    if let Ok((mount, Err(error))) = result {
                        tracing::warn!(%vm,%mount,%error,"deferred mount cleanup failed");
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
