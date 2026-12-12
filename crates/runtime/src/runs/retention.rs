use crate::Runtime;
use firemage_orm::{vm_runs, vms};
use firemage_wire::{IsolationMode, VmSpec};

impl Runtime {
    /// Deletes a Job's finished runs beyond its `keep_latest`, oldest first; active runs are never
    /// counted. Callers hold the VM lock; the row is re-read so a stale copy cannot miss a new limit.
    pub(crate) async fn prune_runs(&self, row: &vms::Model) -> anyhow::Result<usize> {
        let row = firemage_queries::vm(&self.db, &row.owner_id, &row.id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let Some(keep) = spec.retained_runs() else {
            return Ok(0);
        };
        let expired =
            firemage_queries::expired_runs(&self.db, &row.owner_id, &row.id, keep).await?;
        if expired.is_empty() {
            return Ok(0);
        }
        let unit = firemage_trace_context::Unit::new(
            firemage_trace_context::Operation::WorkerRunRetention,
        )
        .with_vm(&row.id)
        .with_items(expired.len());
        unit.run_result(async {
            for run in &expired {
                self.remove_run(&row, run).await?;
                tracing::info!(vm = %row.id, run = run.number, keep, "deleted run beyond keep_latest");
            }
            anyhow::Ok(expired.len())
        })
        .await
    }
    /// Lifecycle hook: a failed prune never fails the transition and is retried at the next one.
    pub(crate) async fn ensure_run_retention(&self, row: &vms::Model) {
        if let Err(error) = self.prune_runs(row).await {
            tracing::warn!(vm = %row.id, "run retention failed: {error:#}");
        }
    }
    /// Files first, then the rows in one transaction, so an interrupted removal leaves a row
    /// that the next pass finishes.
    pub(crate) async fn remove_run(
        &self,
        row: &vms::Model,
        run: &vm_runs::Model,
    ) -> anyhow::Result<u64> {
        self.remove_run_files(row, run).await?;
        firemage_queries::delete_run_records(&self.db, &row.owner_id, &row.id, &run.id).await
    }
    /// Removes `runs/<run>` and, for jailed VMs, the jail hard links that still point at it so
    /// the inodes are freed before the next start wipes the jail root.
    async fn remove_run_files(&self, row: &vms::Model, run: &vm_runs::Model) -> anyhow::Result<()> {
        let dir = self.run_directory(&row.id, &run.id);
        if !dir.exists() {
            return Ok(());
        }
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.security.mode == IsolationMode::Jailed {
            let resources = self.jail_root(row).join("resources");
            let mut entries = tokio::fs::read_dir(&dir).await?;
            while let Some(entry) = entries.next_entry().await? {
                let name = entry.file_name().to_string_lossy().into_owned();
                let jail_name = if name == "disk.ext4" {
                    "rootfs.ext4".to_owned()
                } else if name.starts_with("drive-") && name.ends_with(".img") {
                    name
                } else {
                    continue;
                };
                let link = resources.join(jail_name);
                if firemage_runtime_process::is_same_file(&link, &entry.path()).unwrap_or(false) {
                    tokio::fs::remove_file(link).await?;
                }
            }
        }
        tokio::fs::remove_dir_all(dir).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
