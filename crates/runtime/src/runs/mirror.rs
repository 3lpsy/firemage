use crate::Runtime;
use firemage_orm::{vm_runs, vms};
use firemage_wire::{RunState, VmSpec};
use std::path::Path;

impl Runtime {
    /// Writes the VM state and keeps a Job's active run in step: live states are mirrored,
    /// `stopped`/`failed` finalize the run and then apply `keep_latest`. Callers hold the VM lock.
    pub(crate) async fn set_state(
        &self,
        row: vms::Model,
        state: &str,
        error: Option<String>,
        pid: Option<i32>,
    ) -> anyhow::Result<vms::Model> {
        // Any write, a Start's first among them, means the stopped cleanup must run again.
        self.settled_stops.forget(&row.id);
        let is_job =
            serde_json::from_str::<VmSpec>(&row.spec).is_ok_and(|spec| spec.kind().is_job());
        let mut finalized = false;
        let from = row.state.clone();
        let mut run_number = None;
        if is_job
            && let Some(run) =
                firemage_queries::active_run(&self.db, &row.owner_id, &row.id).await?
        {
            run_number = Some(run.number);
            let run_state = RunState::parse(state);
            if run_state.is_terminal() {
                // Close the run before the VM row flips, so a stopped VM never shows a live run.
                self.finalize_run(&row, run, run_state, error.clone())
                    .await?;
                finalized = true;
            } else if run.state != state {
                firemage_queries::set_run_state(&self.db, run, run_state, None, None, None, None)
                    .await?;
            }
        }
        let row = firemage_queries::set_vm_state(&self.db, row, state, error, pid).await?;
        if from != state {
            tracing::info!(
                vm = %row.id,
                owner = %row.owner_id,
                from = %from,
                to = state,
                run = run_number,
                error = row.error.as_deref(),
                "vm state changed"
            );
        }
        if finalized {
            self.ensure_run_retention(&row).await;
        }
        Ok(row)
    }
    /// Closes a run: finish time, terminal state, guest exit code from its disk, clone sizes.
    pub(crate) async fn finalize_run(
        &self,
        row: &vms::Model,
        run: vm_runs::Model,
        state: RunState,
        error: Option<String>,
    ) -> anyhow::Result<vm_runs::Model> {
        let dir = self.run_directory(&row.id, &run.id);
        let (exit_code, unreadable) = self.run_exit_code(row, &dir).await;
        let error = error.or(unreadable);
        let rows = firemage_queries::count_events_in_scope(
            &self.db,
            &row.owner_id,
            &row.id,
            Some(&run.id),
        )
        .await?;
        firemage_queries::set_run_network_totals(
            &self.db,
            &run.id,
            rows,
            self.netmon().pcap_bytes(&row.id, Some(&run.id)),
        )
        .await?;
        firemage_queries::set_run_state(
            &self.db,
            run,
            state,
            error,
            exit_code,
            Some(firemage_queries::now()),
            Some(disk_bytes(&dir)),
        )
        .await
    }
    /// `firemage/output/exit-code` from the run disk: `(None, None)` when the guest never
    /// wrote it, `(None, Some(reason))` when the disk could not be read at all.
    async fn run_exit_code(&self, row: &vms::Model, dir: &Path) -> (Option<i32>, Option<String>) {
        let Ok(spec) = serde_json::from_str::<VmSpec>(&row.spec) else {
            return (None, None);
        };
        let disk = dir.join("disk.ext4");
        if !disk.is_file() {
            return (None, None);
        }
        let destination = dir.join(format!("exit-code-{}", uuid::Uuid::new_v4()));
        let extracted = self
            .extract_output(
                &row.id,
                spec.security.mode,
                &disk,
                "firemage/output/exit-code",
                &destination,
            )
            .await;
        let code = std::fs::read_to_string(&destination)
            .ok()
            .and_then(|text| text.trim().parse().ok());
        let _ = tokio::fs::remove_file(destination).await;
        match extracted {
            Ok(()) => (code, None),
            // debugfs reports a missing file on stderr; that is the guest's doing, not a fault.
            Err(error) if format!("{error:#}").contains("File not found") => (None, None),
            Err(error) => {
                tracing::warn!(vm = %row.id, "exit code unreadable: {error:#}");
                (None, Some(format!("exit code unreadable: {error:#}")))
            }
        }
    }
}

/// Apparent size of the run's disk clones; an upper bound where extents are shared.
pub(crate) fn disk_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name == "disk.ext4" || (name.starts_with("drive-") && name.ends_with(".img"))
        })
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .sum()
}
