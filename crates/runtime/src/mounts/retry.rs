use crate::state_lock::StateLock;
use crate::{Runtime, edit::Journal};
use anyhow::Context;
use firemage_guest_control_protocol::Command;
use firemage_trace_context::{Operation, Unit};
use firemage_wire::VmSpec;

impl Runtime {
    // The journal fixes the replacement generation before either side admits new writers.
    pub(crate) async fn reconcile_mount_retry(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<()> {
        let unit = Unit::new(Operation::MountSync).with_vm(&row.id);
        let renewed = super::logged::logged(
            &row.id,
            "retry",
            self.renew_mount_binding(row, spec, journal),
        );
        unit.run_result(renewed).await
    }

    async fn renew_mount_binding(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            journal.generations.len() == 1,
            "invalid mount retry journal"
        );
        let (mount, generation) = journal
            .generations
            .iter()
            .next()
            .context("missing mount retry generation")?;
        let (mount, generation) = (mount.clone(), *generation);
        tracing::info!(%mount, generation, "renewing a mount binding");
        self.ensure_live_update_active(&row.id)?;
        self.ensure_mount_access_current(&row.owner_id, &mount)?;
        self.mount_run_exchange(row, spec, 0, Command::MountCapabilities)
            .await?;
        let run = self
            .guest_mount_run_identity(row)?
            .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
        self.cancel_mount_attachment(&row.id, &mount);
        self.fence_mount_transfers(&row.id, Some(&mount)).await?;
        let status = self.guest_control_status(row, spec).await?;
        let binding = status
            .mounts
            .iter()
            .find(|binding| binding.config.attachment.mount_id == mount)
            .ok_or_else(|| anyhow::anyhow!("mount attachment disappeared"))?;
        anyhow::ensure!(
            binding.generation == generation
                || binding.generation.checked_add(1) == Some(generation),
            "mount retry generation changed"
        );
        if binding.generation != generation {
            self.change_guest_control(
                row,
                spec,
                Command::RenewMount {
                    run_token: run.run_token,
                    mount_id: mount.clone(),
                    expected_binding_generation: binding.generation,
                    binding_generation: generation,
                },
            )
            .await?;
        } else {
            self.record_guest_control_status(row, &status)?;
        }
        self.ensure_live_update_active(&row.id)?;
        let run = self
            .guest_mount_run_identity(row)?
            .ok_or_else(|| anyhow::anyhow!("mount run disappeared"))?;
        let binding = run
            .current_bindings
            .iter()
            .find(|binding| binding.config.attachment.mount_id == mount)
            .ok_or_else(|| anyhow::anyhow!("mount attachment disappeared"))?
            .clone();
        self.renew_mount_comparisons(row, &binding).await?;
        let supervisor = self.ensure_mount_supervisor(row, spec, &run, false).await?;
        supervisor
            .bindings
            .lock_checked("mount binding admissions")?
            .insert(mount.clone(), supervisor.cancelled.child_token());
        supervisor
            .admitted
            .lock_checked("mount admitted bindings")?
            .remove(&mount);
        self.enqueue_mount_bindings(&supervisor, row, spec, &[binding], Default::default())
            .await?;
        journal.synchronized = vec![mount];
        self.save_update_journal(journal)?;
        self.clear_update_journal(&row.id)
    }
}
