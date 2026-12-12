use crate::{Runtime, edit::Journal};
use firemage_guest_control_protocol::{Binding, Command, Status};
use firemage_mount_types::Direction;
use firemage_wire::VmSpec;
use std::collections::BTreeMap;
use tracing::Instrument;

impl Runtime {
    pub(crate) async fn live_mount_bindings(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        status: &Status,
        generations: &BTreeMap<String, u64>,
    ) -> anyhow::Result<Vec<Binding>> {
        let mut bindings = Vec::new();
        for attachment in &spec.mounts {
            let current = status
                .mounts
                .iter()
                .find(|binding| binding.config.attachment.is_data_binding_equal(attachment));
            let config = self
                .guest_attachment_config(&row.owner_id, attachment)
                .await?;
            if let Some(current) = current {
                self.ensure_guest_ignores_current(&row.owner_id, attachment, &current.config)
                    .await?;
            }
            if !generations.contains_key(&attachment.mount_id)
                && let Some(current) = current.filter(|binding| {
                    binding.config.limits == config.limits
                        && binding.config.filter() == config.filter()
                })
            {
                bindings.push(current.clone());
                continue;
            }
            bindings.push(Binding {
                generation: generations
                    .get(&attachment.mount_id)
                    .copied()
                    .or_else(|| current.map(|binding| binding.generation))
                    .unwrap_or(1),
                config,
            });
        }
        Ok(bindings)
    }

    pub(crate) async fn freeze_live_mounts(
        &self,
        row: &firemage_orm::vms::Model,
        previous: &VmSpec,
        candidate: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<()> {
        super::logged::logged(&row.id, "live freeze", async {
            self.begin_live_mount_phase(&row.id);
            let result = self
                .freeze_live_mounts_within(row, previous, candidate, journal)
                .await;
            self.end_live_mount_phase(&row.id);
            result.map_err(|_| {
                firemage_errors::upstream!("mount synchronization phase exceeded 60 seconds")
            })?
        })
        .await
    }

    async fn freeze_live_mounts_within(
        &self,
        row: &firemage_orm::vms::Model,
        previous: &VmSpec,
        candidate: &VmSpec,
        journal: &mut Journal,
    ) -> Result<anyhow::Result<()>, tokio::time::error::Elapsed> {
        tokio::time::timeout_at(self.live_mount_deadline(&row.id), async {
            let status = self.guest_control_status(row, previous).await?;
            if self
                .live_mount_bindings(row, candidate, &status, &journal.generations)
                .await?
                == status.mounts
            {
                return Ok(());
            }
            journal.frozen = true;
            self.save_update_journal(journal)?;
            self.stop_mount_supervisor(&row.id).await?;
            self.change_guest_control(row, previous, Command::Freeze)
                .await?;
            let outgoing = status
                .mounts
                .iter()
                .filter(|binding| {
                    binding.config.attachment.direction != Direction::HostToVm
                        && !candidate.mounts.iter().any(|attachment| {
                            attachment.is_data_binding_equal(&binding.config.attachment)
                        })
                })
                .cloned()
                .collect::<Vec<_>>();
            if !outgoing.is_empty() {
                self.reconcile_mount_bindings(
                    row,
                    previous,
                    &outgoing,
                    self.live_mount_deadline(&row.id),
                )
                .await?;
                self.stop_mount_supervisor(&row.id).await?;
            }
            anyhow::Ok(())
        })
        .await
    }

    pub(crate) async fn apply_live_mounts(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> anyhow::Result<()> {
        super::logged::logged(&row.id, "live apply", async {
            self.begin_live_mount_phase(&row.id);
            let result = self.apply_live_mounts_within(row, spec, journal).await;
            self.end_live_mount_phase(&row.id);
            result.map_err(|_| {
                firemage_errors::upstream!("mount synchronization phase exceeded 60 seconds")
            })??;
            // A newly attached mount's worker lines now also belong to this VM.
            for attachment in &spec.mounts {
                self.refresh_mount_worker_logs(&attachment.mount_id).await?;
            }
            anyhow::Ok(())
        })
        .await
    }

    async fn apply_live_mounts_within(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &mut Journal,
    ) -> Result<anyhow::Result<()>, tokio::time::error::Elapsed> {
        tokio::time::timeout_at(self.live_mount_deadline(&row.id), async {
            let status = self.guest_control_status(row, spec).await?;
            let bindings = self
                .live_mount_bindings(row, spec, &status, &journal.generations)
                .await?;
            if bindings == status.mounts && !journal.frozen {
                return Ok(());
            }
            journal.frozen = true;
            self.save_update_journal(journal)?;
            self.stop_mount_supervisor(&row.id).await?;
            self.change_guest_control(row, spec, Command::Freeze)
                .await?;
            if bindings != status.mounts {
                self.change_guest_control(
                    row,
                    spec,
                    Command::ReplaceMounts {
                        bindings: bindings.clone(),
                    },
                )
                .await?;
            }
            // Unchanged roots also need a fresh durable report after this owner's suspension.
            self.reconcile_mount_bindings(row, spec, &bindings, self.live_mount_deadline(&row.id))
                .await?;
            journal.synchronized = bindings
                .iter()
                .map(|binding| binding.config.attachment.mount_id.clone())
                .collect();
            self.save_update_journal(journal)?;
            anyhow::Ok(())
        })
        .await
    }

    pub(crate) async fn reconcile_mount_bindings(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        bindings: &[Binding],
        deadline: tokio::time::Instant,
    ) -> anyhow::Result<()> {
        let run = self
            .guest_mount_run_identity(row)?
            .ok_or_else(|| firemage_errors::conflict!("compatible mount run is unavailable"))?;
        let supervisor = self.ensure_mount_supervisor(row, spec, &run, false).await?;
        let requests = self
            .enqueue_mount_bindings(
                &supervisor,
                row,
                spec,
                bindings,
                super::supervisor::PassOptions {
                    deadline: Some(deadline),
                    ..Default::default()
                },
            )
            .await?;
        self.await_mount_bindings(&supervisor, &requests, deadline)
            .await
    }

    pub(crate) async fn detach_live_mount(&self, vm: &str, mount: &str) -> anyhow::Result<()> {
        let unit =
            firemage_trace_context::Unit::new(firemage_trace_context::Operation::MountDetach)
                .with_vm(vm);
        let detach = unit.run_result(self.detach_live_mount_stream(vm, mount));
        super::logged::logged(
            vm,
            "detach",
            detach.instrument(tracing::debug_span!("detach", mount)),
        )
        .await
    }

    async fn detach_live_mount_stream(&self, vm: &str, mount: &str) -> anyhow::Result<()> {
        self.untrack_mount_stream(vm, mount);
        if let Ok(worker) = self.mount_worker(mount).await {
            let id = vm.to_owned();
            let mut task = crate::spawn_operation(super::manager::call(worker, move |handle| {
                handle.detach(&id)
            }));
            if !matches!(
                tokio::time::timeout(std::time::Duration::from_secs(2), &mut task).await,
                Ok(Ok(Ok(())))
            ) {
                self.fence_mount_transfers(vm, Some(mount)).await?;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(3), task)
                    .await
                    .map_err(|_| {
                        anyhow::anyhow!("mount detach did not settle after transfer shutdown")
                    })?;
            }
        }
        if let Some(ids) = self.mount_streams.lock().await.get_mut(vm) {
            ids.retain(|id| id != mount);
        }
        Ok(())
    }
}
