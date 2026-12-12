use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_orm::{vm_runs, vms};
use firemage_wire::{Run, RunDelete, RunList, RunState, VmSpec};
use std::path::PathBuf;

impl Runtime {
    pub async fn runs(&self, owner: &str, id: &str) -> anyhow::Result<RunList> {
        firemage_queries::vm(&self.db, owner, id).await?;
        let mut runs: Vec<_> = firemage_queries::runs(&self.db, owner, id)
            .await?
            .into_iter()
            .map(firemage_queries::run_view)
            .collect();
        let directory = self.directory(id).join("runs");
        crate::spawn_blocking_operation(move || {
            for run in &mut runs {
                run.disk_usage = super::storage::measure(&directory.join(&run.id));
            }
            RunList { runs }
        })
        .await
        .map_err(Into::into)
    }
    pub async fn run(&self, owner: &str, id: &str, run_id: &str) -> anyhow::Result<Run> {
        firemage_queries::vm(&self.db, owner, id).await?;
        let mut run =
            firemage_queries::run_view(firemage_queries::run(&self.db, owner, id, run_id).await?);
        let directory = self.run_directory(id, run_id);
        crate::spawn_blocking_operation(move || {
            run.disk_usage = super::storage::measure(&directory);
            run
        })
        .await
        .map_err(Into::into)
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
            firemage_errors::ensure_state!(
                RunState::parse(&run.state).is_terminal(),
                "run #{} is still active; stop the VM before deleting it",
                run.number
            );
            runs.push(run);
        }
        let mut deleted = 0;
        for run in runs {
            deleted += self.remove_run(&row, &run).await?;
        }
        Ok(deleted)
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
                .expected(firemage_errors::Kind::NotFound, "no runs yet"),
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
            firemage_errors::ensure_state!(
                RunState::parse(&run.state).is_terminal(),
                "run #{} is still active; {purpose} requires a finished run",
                run.number
            );
            let disk = self.run_directory(id, &run.id).join("disk.ext4");
            return Ok((spec, disk));
        }
        firemage_errors::ensure_state!(row.state == "stopped", "{purpose} requires a stopped VM");
        self.ensure_stopped_process(&row).await?;
        Ok((spec, self.directory(id).join("rootfs.ext4")))
    }
}
