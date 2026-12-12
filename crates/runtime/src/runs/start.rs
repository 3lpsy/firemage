use super::RunDisks;
use crate::Runtime;
use firemage_firecracker::Firecracker;
use firemage_orm::vms;
use firemage_wire::{RunOverrides, VmSpec};
use serde_json::json;

impl Runtime {
    /// Job start: effective spec, fresh base, new run row, per-run clones, then launch, prepare
    /// and boot with that spec. Failures before the run row leave the VM `failed` with no run;
    /// later failures finalize the run as `failed` through the state mirror.
    pub(crate) async fn start_job(
        &self,
        row: &mut vms::Model,
        fc: &Firecracker,
        spec: &VmSpec,
        overrides: Option<RunOverrides>,
    ) -> anyhow::Result<String> {
        firemage_errors::ensure_state!(
            firemage_queries::active_run(&self.db, &row.owner_id, &row.id)
                .await?
                .is_none(),
            "a run of this Job is still active; stop it first"
        );
        // Finishes removals a crash interrupted and applies a lowered limit before the clone.
        self.ensure_run_retention(row).await;
        let effective = match &overrides {
            Some(overrides) => overrides.apply(spec)?,
            None => spec.clone(),
        };
        self.ensure_isolation_policy(&effective)?;
        self.settle_rebuild(row, spec).await?;
        *row = self.set_state(row.clone(), "starting", None, None).await?;
        self.ensure_fresh_base(&row.id, &effective).await?;
        self.materialize_assets(row, &effective).await?;
        self.mounts_preflight(&row.owner_id, &row.id, &effective)
            .await?;
        self.services_preflight(&row.owner_id, &effective).await?;
        let recorded = overrides
            .filter(|overrides| !overrides.is_empty())
            .map(|overrides| serde_json::to_string(&overrides))
            .transpose()?;
        let run = firemage_queries::insert_run(&self.db, &row.owner_id, &row.id, recorded).await?;
        tracing::info!(vm = %row.id, run = %run.id, number = run.number, overrides = run.overrides.is_some(), "job run created");
        let disks = self.run_disks(&row.id, &run.id, &effective);
        self.clone_run_disks(&row.id, &disks).await?;
        tracing::debug!(vm = %row.id, run = %run.id, drives = disks.drives.len(), "job run disks cloned");
        self.launch_process(row, &effective, &disks, false).await?;
        self.prepare(row, fc, &effective, &disks).await?;
        self.ensure_live_update_active(&row.id)?;
        fc.call("PUT", "/actions", json!({"action_type":"InstanceStart"}))
            .await?;
        self.mounts_start(row, &effective, crate::mounts::StartMode::Initial)
            .await?;
        Ok(run.id)
    }
    /// Creates the run directory and clones the base plus every writable drive into it.
    async fn clone_run_disks(&self, vm_id: &str, disks: &RunDisks) -> anyhow::Result<()> {
        let dir = self.directory(vm_id);
        tokio::fs::create_dir_all(&disks.logs).await?;
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&disks.logs, std::fs::Permissions::from_mode(0o700)).await?;
        let mut pairs = vec![(dir.join("rootfs.ext4"), disks.root.clone())];
        for (id, path) in &disks.drives {
            if path.starts_with(&disks.logs) {
                pairs.push((dir.join(super::drive_file(id)), path.clone()));
            }
        }
        crate::spawn_blocking_operation(move || {
            for (base, dest) in pairs {
                super::clone_disk(&base, &dest)?;
            }
            std::io::Result::Ok(())
        })
        .await??;
        Ok(())
    }
}
