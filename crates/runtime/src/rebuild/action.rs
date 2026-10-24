use super::next::{NEXT_DISK, NEXT_RECORD, NextRecord};
use crate::Runtime;
use anyhow::Context;
use firemage_wire::{Asset, Vm, VmSpec};

impl Runtime {
    /// Rebuilds a stopped Persistent VM's root disk from its image, or from `rootfs` when
    /// given. Volumes, drives, grants, address and runs stay; root disk changes are lost.
    pub async fn rebuild_vm(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        // Client disconnects cannot abandon a half-built disk or release locks early.
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        let revision = revision.map(str::to_owned);
        self.spawn_operation(async move {
            let (spec, base) = runtime
                .build_next_rootfs(&owner, &id, rootfs, revision.as_deref())
                .await?;
            runtime.commit_rebuild(&owner, &id, spec, &base).await
        })?
        .await?
    }

    // Phase one, under the VM lock only: build `rootfs-next.ext4` and its record. Returns the
    // spec to save and the revision it was read at; a stale If-Match fails before the pull.
    pub(super) async fn build_next_rootfs(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
    ) -> anyhow::Result<(VmSpec, String)> {
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let stored: VmSpec = serde_json::from_str(&row.spec)?;
        let base = firemage_wire::vm_spec_revision(&stored)?;
        if revision.is_some_and(|revision| revision.trim_matches('"') != base) {
            return Err(crate::edit::VmRevisionConflict.into());
        }
        anyhow::ensure!(
            !stored.kind().is_job() && stored.socket.is_none(),
            "rebuild applies to Persistent managed VMs; a Job rebuilds its base on the next start after its image, command or drives change"
        );
        self.ensure_rebuild_stopped(&row).await?;
        self.ensure_no_pending_update(id)?;
        let mut spec = stored.clone();
        if let Some(rootfs) = rootfs {
            spec.rootfs = Some(rootfs);
        }
        spec.validate()?;
        self.ensure_isolation_policy(&spec)?;
        self.validate_dependencies(owner, &spec).await?;
        let mut asset = spec.rootfs.clone().context("rootfs required for rebuild")?;
        // Local images pass the same root checks as a first materialization.
        if let Asset::Local { path } = &mut asset {
            let roots = self.config.local_asset_roots.as_deref().unwrap_or_default();
            *path = crate::isolation::ensure_allowed_path(path, roots, true)?;
            crate::isolation::ensure_trusted_path(path)?;
        }
        let directory = self.directory(id);
        tokio::fs::create_dir_all(&directory).await?;
        // Leftovers settle as a start would: a saved rebuild that never swapped finishes.
        self.settle_rebuild(&row, &stored).await?;
        let command = spec.workload.as_ref().and_then(|w| w.command.as_deref());
        let built = async {
            self.materialize_asset(&row, &asset, &directory.join(NEXT_DISK), command)
                .await?;
            firemage_config::write_private(
                &directory.join(NEXT_RECORD),
                &serde_json::to_vec(&NextRecord::of(&spec)?)?,
            )
        }
        .await;
        if built.is_err() {
            self.discard_rebuild(id).await?;
        }
        built.map(|()| (spec, base))
    }

    // Phase two: save against the revision phase one read, so an edit made during the pull
    // conflicts instead of being overwritten, then swap the disk under the same locks.
    pub(super) async fn commit_rebuild(
        &self,
        owner: &str,
        id: &str,
        spec: VmSpec,
        base: &str,
    ) -> anyhow::Result<Vm> {
        let _catalog = self.lock("egress-catalog").await;
        let _services = self.lock("service-maps").await;
        let _mounts = self.lock("mount-catalog").await;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let saved = async {
            self.ensure_rebuild_stopped(&row).await?;
            self.update_checked(owner, id, spec, Some(base), crate::edit::EditMode::Save)
                .await
                .map(|edit| edit.vm)
        }
        .await;
        match saved {
            Ok(vm) => {
                let row = firemage_queries::vm(&self.db, owner, id).await?;
                self.settle_rebuild(&row, &serde_json::from_str(&row.spec)?)
                    .await?;
                Ok(vm)
            }
            Err(error) => {
                self.discard_rebuild(id).await?;
                Err(error)
            }
        }
    }

    // The VM may have started while phase one released the lock.
    async fn ensure_rebuild_stopped(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.is_vm_stopped(row).await,
            "stop the VM before rebuilding its root disk"
        );
        Ok(())
    }
}
