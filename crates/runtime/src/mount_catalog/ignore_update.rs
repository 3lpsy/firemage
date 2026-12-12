use crate::{Runtime, edit::CatalogUpdate};
use firemage_guest_control_protocol::Command;
use firemage_wire::{MountDefinition, MountUpdate, VmSpec};
use std::collections::BTreeSet;

pub(super) fn is_ignore_only(before: &MountDefinition, after: &MountDefinition) -> bool {
    let mut expected = before.clone();
    expected.ignore.clone_from(&after.ignore);
    expected.include.clone_from(&after.include);
    expected == *after
}

impl Runtime {
    pub(super) async fn update_mount_ignores(
        &self,
        previous: firemage_orm::mounts::Model,
        input: MountUpdate,
        allow_live: bool,
    ) -> anyhow::Result<firemage_orm::mounts::Model> {
        let references = firemage_queries::mount_references(&self.db, &previous.id).await?;
        let ids: BTreeSet<_> = references.into_iter().map(|row| row.vm_id).collect();
        let (mut guards, mut rows) = (Vec::new(), Vec::new());
        let mut active = Vec::new();
        for id in &ids {
            guards.push(self.lock(id).await);
            let row = firemage_queries::vm_by_id(&self.db, id).await?;
            let row = self.refresh_for_edit(row).await?;
            self.ensure_shutdown_not_pending(&row)?;
            if !allow_live && !self.is_vm_stopped(&row).await {
                let label = if row.owner_id == previous.owner_id {
                    &row.name
                } else {
                    &row.id
                };
                active.push(format!("{label} ({})", row.state));
            }
            firemage_errors::ensure_state!(
                !allow_live || self.is_vm_stopped(&row).await || row.state == "running",
                "mount filter changes require running or stopped VMs; {} is {}",
                row.id,
                row.state
            );
            rows.push(row);
        }
        firemage_errors::ensure_state!(
            active.is_empty(),
            "stop VMs using this mount before changing it: {}",
            active.join(", ")
        );
        let before: MountDefinition = serde_json::from_str(&previous.spec)?;
        if before.filter() != input.definition.filter() {
            self.ensure_ignore_history_capacity(&previous.id, &input.definition.filter())?;
        }
        firemage_queries::ensure_mount_references_within(&self.db, &previous.id, &ids).await?;
        let admissions = rows
            .iter()
            .map(|row| self.begin_live_update(&row.id))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let phases = IgnorePhases::new(self, &rows);
        let mut update = self.begin_catalog_update(
            "mount-ignore",
            &previous.id,
            &previous.owner_id,
            previous.spec.clone(),
            serde_json::to_string(&input.definition)?,
            &rows,
        )?;
        let result = async {
            self.suspend_ignore_update(&update).await?;
            let _configuration = self.lock(&format!("mount-config:{}", previous.id)).await;
            self.shutdown_mount_worker(&previous.id).await?;
            self.replace_ignore_projection(&update, &input.definition)
                .await?;
            firemage_queries::update_mount(
                &self.db,
                &previous.owner_id,
                &previous.id,
                &input,
                &previous.source_identity,
                &ids,
            )
            .await
        }
        .await;
        if let Some(error) = rows
            .iter()
            .find_map(|row| self.ensure_live_update_active(&row.id).err())
        {
            update.error = Some(error.to_string());
            self.save_catalog_update(&update)?;
            return Err(error);
        }
        drop(phases);
        drop(admissions);
        // The database decides rollback versus completion, including an interrupted commit.
        let recovered = self.recover_mount_ignore_update(&update).await;
        if let Err(error) = recovered {
            update.error = Some(format!("{error:#}"));
            self.save_catalog_update(&update)?;
            anyhow::bail!(
                "Mount {} filter update is incomplete: {error:#}. Refresh an attached VM to retry.",
                previous.name
            );
        }
        result
    }

    pub(crate) fn ensure_mount_catalog_ready(&self, id: &str) -> anyhow::Result<()> {
        firemage_errors::ensure_state!(
            !self
                .catalog_updates()?
                .iter()
                .any(|update| update.kind == "mount-ignore" && update.resource == id),
            "mount filter update is pending; synchronization is suspended"
        );
        Ok(())
    }

    async fn ignore_update_vms(
        &self,
        update: &CatalogUpdate,
    ) -> anyhow::Result<Vec<firemage_orm::vms::Model>> {
        let mut rows = Vec::new();
        for saved in &update.vms {
            let row = match firemage_queries::vm_by_id(&self.db, &saved.id).await {
                Ok(row) => row,
                Err(error) if error.is::<firemage_queries::NotFound>() => continue,
                Err(error) => return Err(error),
            };
            if self.is_vm_stopped(&row).await {
                continue;
            }
            firemage_errors::ensure_state!(
                row.pid == saved.pid && row.process_start == saved.start,
                "mount filter update VM process changed: {}",
                row.id
            );
            firemage_errors::ensure_state!(
                row.state == "running",
                "mount filter update waits for VM {} to run or stop",
                row.id
            );
            rows.push(row);
        }
        Ok(rows)
    }

    async fn suspend_ignore_update(&self, update: &CatalogUpdate) -> anyhow::Result<()> {
        for row in self.ignore_update_vms(update).await? {
            self.ensure_live_update_active(&row.id)?;
            self.stop_mount_supervisor(&row.id).await?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            self.change_guest_control(&row, &spec, Command::Freeze)
                .await?;
        }
        Ok(())
    }

    async fn replace_ignore_projection(
        &self,
        update: &CatalogUpdate,
        definition: &MountDefinition,
    ) -> anyhow::Result<()> {
        for row in self.ignore_update_vms(update).await? {
            self.ensure_live_update_active(&row.id)?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            let status = self.guest_control_status(&row, &spec).await?;
            let mut bindings = status.mounts.clone();
            let binding = bindings
                .iter_mut()
                .find(|binding| binding.config.attachment.mount_id == update.resource)
                .ok_or_else(|| anyhow::anyhow!("mount binding missing in VM {}", row.id))?;
            binding.config.ignore.clone_from(&definition.ignore);
            binding.config.include.clone_from(&definition.include);
            if bindings != status.mounts {
                self.change_guest_control(&row, &spec, Command::ReplaceMounts { bindings })
                    .await.map_err(|error| firemage_errors::upstream!("mount filters were not accepted by VM {}; restart with a compatible guest agent if needed: {error:#}", row.id))?;
            }
        }
        Ok(())
    }

    pub(crate) async fn recover_mount_ignore_update(
        &self,
        update: &CatalogUpdate,
    ) -> anyhow::Result<()> {
        let current_vms = self.ignore_update_vms(update).await?;
        let _admissions = current_vms
            .iter()
            .map(|row| self.begin_live_update(&row.id))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let _phases = IgnorePhases::new(self, &current_vms);
        let row = firemage_queries::mount_owned(&self.db, &update.owner, &update.resource).await?;
        firemage_errors::ensure_state!(
            row.spec == update.before || row.spec == update.after,
            "mount changed outside its incomplete filter update"
        );
        let definition: MountDefinition = serde_json::from_str(&row.spec)?;
        self.suspend_ignore_update(update).await?;
        {
            let _configuration = self
                .lock(&format!("mount-config:{}", update.resource))
                .await;
            self.shutdown_mount_worker(&update.resource).await?;
            self.replace_ignore_projection(update, &definition).await?;
            if row.spec == update.after {
                let before: MountDefinition = serde_json::from_str(&update.before)?;
                if before.filter() != definition.filter() {
                    self.record_ignore_transition(
                        &update.resource,
                        &update.operation,
                        &definition.filter(),
                    )?;
                }
            }
        }
        let rows = self.ignore_update_vms(update).await?;
        for row in &rows {
            self.ensure_live_update_active(&row.id)?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            // All writers are fenced. A filter edit does not need a completed full sync to thaw.
            self.abort_live_workload(row, &spec).await?;
        }
        self.finish_catalog_update(update)?;
        for row in &rows {
            self.ensure_live_update_active(&row.id)?;
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            self.queue_vm_mount_recovery(row, &spec).await?;
        }
        Ok(())
    }
}

struct IgnorePhases {
    runtime: Runtime,
    ids: Vec<String>,
}
impl IgnorePhases {
    fn new(runtime: &Runtime, rows: &[firemage_orm::vms::Model]) -> Self {
        for row in rows {
            runtime.begin_live_mount_phase(&row.id);
        }
        Self {
            runtime: runtime.clone(),
            ids: rows.iter().map(|row| row.id.clone()).collect(),
        }
    }
}
impl Drop for IgnorePhases {
    fn drop(&mut self) {
        for id in &self.ids {
            self.runtime.end_live_mount_phase(id);
        }
    }
}
