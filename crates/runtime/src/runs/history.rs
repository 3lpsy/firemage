use crate::Runtime;
use anyhow::Context;
use firemage_orm::{vm_runs, vms};
use firemage_wire::{IsolationMode, Run, RunDelete, RunList, RunState, VmSpec};
use std::path::PathBuf;

impl Runtime {
    pub async fn runs(&self, owner: &str, id: &str) -> anyhow::Result<RunList> {
        firemage_queries::vm(&self.db, owner, id).await?;
        Ok(RunList {
            runs: firemage_queries::runs(&self.db, owner, id)
                .await?
                .into_iter()
                .map(firemage_queries::run_view)
                .collect(),
        })
    }
    pub async fn run(&self, owner: &str, id: &str, run_id: &str) -> anyhow::Result<Run> {
        firemage_queries::vm(&self.db, owner, id).await?;
        Ok(firemage_queries::run_view(
            firemage_queries::run(&self.db, owner, id, run_id).await?,
        ))
    }
    /// Deletes terminal runs with their files. Every id is checked before anything is removed,
    /// so a bad id fails the whole request and leaves every run in place.
    pub async fn delete_runs(&self, owner: &str, id: &str, ids: &[String]) -> anyhow::Result<u64> {
        RunDelete { ids: ids.to_vec() }.validate()?;
        let _guard = self.lock(id).await;
        let row = self
            .refresh(firemage_queries::vm(&self.db, owner, id).await?)
            .await?;
        let mut runs = Vec::new();
        for run_id in ids {
            let run = firemage_queries::run(&self.db, owner, id, run_id).await?;
            anyhow::ensure!(
                RunState::parse(&run.state).is_terminal(),
                "run #{} is still active; stop the VM before deleting it",
                run.number
            );
            runs.push(run);
        }
        let mut deleted = 0;
        for run in runs {
            self.remove_run_files(&row, &run).await?;
            firemage_queries::delete_events(&self.db, owner, id, Some(&run.id)).await?;
            deleted +=
                firemage_queries::delete_runs(&self.db, owner, id, std::slice::from_ref(&run.id))
                    .await?;
        }
        Ok(deleted)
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
                if crate::process::is_same_file(&link, &entry.path()).unwrap_or(false) {
                    tokio::fs::remove_file(link).await?;
                }
            }
        }
        tokio::fs::remove_dir_all(dir).await?;
        Ok(())
    }
    /// The run a read targets: the named one, else the latest.
    pub(crate) async fn resolve_run(
        &self,
        row: &vms::Model,
        run: Option<&str>,
    ) -> anyhow::Result<vm_runs::Model> {
        match run {
            Some(run_id) => firemage_queries::run(&self.db, &row.owner_id, &row.id, run_id).await,
            None => firemage_queries::runs(&self.db, &row.owner_id, &row.id)
                .await?
                .into_iter()
                .next()
                .context("no runs yet"),
        }
    }
    /// Directory holding serial and Firecracker logs: the VM dir, or one run of a Job.
    pub async fn log_directory(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<PathBuf> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.kind().is_job() {
            return Ok(self.directory(id));
        }
        let run = self.resolve_run(&row, run).await?;
        Ok(self.run_directory(id, &run.id))
    }
    /// Root disk a host read may open: a stopped Persistent VM's disk or a terminal run's clone.
    /// Callers hold the VM lock; `purpose` names the operation in the refusal message.
    pub(crate) async fn readable_disk(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
        purpose: &str,
    ) -> anyhow::Result<(VmSpec, PathBuf)> {
        let row = self
            .refresh(firemage_queries::vm(&self.db, owner, id).await?)
            .await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.kind().is_job() {
            let run = self.resolve_run(&row, run).await?;
            anyhow::ensure!(
                RunState::parse(&run.state).is_terminal(),
                "run #{} is still active; {purpose} requires a finished run",
                run.number
            );
            let disk = self.run_directory(id, &run.id).join("disk.ext4");
            return Ok((spec, disk));
        }
        anyhow::ensure!(row.state == "stopped", "{purpose} requires a stopped VM");
        self.ensure_stopped_process(&row).await?;
        Ok((spec, self.directory(id).join("rootfs.ext4")))
    }
}
