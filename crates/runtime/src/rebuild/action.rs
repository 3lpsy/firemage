use super::next::{NEXT_DISK, NEXT_RECORD, NextRecord};
use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_vm_log_layer::vm_span;
use firemage_wire::{Asset, Vm, VmAction, VmMaintenanceKind, VmMaintenancePhase, VmSpec};
use tracing::Instrument;

impl Runtime {
    /// Replaces a stopped VM's root or Job base disk. Persistent root changes are lost;
    /// volumes, grants, addresses and completed Job runs stay.
    pub async fn rebuild_vm(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        self.rebuild_vm_with_start(owner, id, rootfs, revision, false)
            .await
    }

    pub async fn rebuild_vm_with_start(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
        start: bool,
    ) -> anyhow::Result<Vm> {
        // Authorizes the VM before anything reaches its log.
        firemage_queries::vm(&self.db, owner, id).await?;
        let span = vm_span!(id, Disk, action = "rebuild");
        let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmRebuild)
            .with_vm(id);
        // Client disconnects cannot abandon a half-built disk or release locks early.
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        let revision = revision.map(str::to_owned);
        let rebuild = async move {
            let started = std::time::Instant::now();
            tracing::info!(start, "root disk rebuild started");
            let result = Box::pin(runtime.rebuild_and_start(
                &owner,
                &id,
                rootfs,
                revision.as_deref(),
                start,
            ))
            .await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match &result {
                Ok(_) => tracing::info!(elapsed_ms, "root disk rebuild finished"),
                Err(error) => tracing::error!(
                    elapsed_ms,
                    error = %format_args!("{error:#}"),
                    "root disk rebuild failed"
                ),
            }
            result
        };
        self.spawn_operation(unit.run_result(rebuild).instrument(span))?
            .await?
    }

    async fn rebuild_and_start(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
        start: bool,
    ) -> anyhow::Result<Vm> {
        let (spec, base, mut operation) = self
            .build_next_rootfs(owner, id, rootfs, revision, start)
            .await?;
        let result = async {
            operation.phase(VmMaintenancePhase::Replacing)?;
            let vm = self.commit_rebuild(owner, id, spec, &base).await?;
            if start {
                operation.phase(VmMaintenancePhase::Starting)?;
                Box::pin(self.action_inner(
                    owner,
                    id,
                    VmAction::start(),
                    Some((&operation.operation.id, &vm.spec_revision)),
                ))
                .await
                .context("Root disk was rebuilt, but starting the VM failed")
            } else {
                Ok(vm)
            }
        }
        .await;
        if result.is_err() {
            let _vm = self.lock(id).await;
            self.discard_rebuild(id).await?;
        }
        operation.finish(&result)?;
        result?;
        self.view_current(firemage_queries::vm(&self.db, owner, id).await?)
    }

    // Phase one, under the VM lock only: build `rootfs-next.ext4` and its record. Returns the
    // spec to save and the revision it was read at; a stale If-Match fails before the pull.
    pub(super) async fn build_next_rootfs(
        &self,
        owner: &str,
        id: &str,
        rootfs: Option<Asset>,
        revision: Option<&str>,
        start: bool,
    ) -> anyhow::Result<(VmSpec, String, crate::maintenance::Maintenance)> {
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        self.ensure_maintenance_available(id, None)?;
        let stored: VmSpec = serde_json::from_str(&row.spec)?;
        let base = firemage_wire::vm_spec_revision(&stored)?;
        if revision.is_some_and(|revision| revision.trim_matches('"') != base) {
            return Err(crate::edit::VmRevisionConflict.into());
        }
        firemage_errors::ensure_valid!(stored.socket.is_none(), "rebuild requires a managed VM");
        firemage_errors::ensure_valid!(
            !start || !stored.kind().is_job(),
            "a Job base refresh does not start a run"
        );
        self.ensure_rebuild_stopped(&row).await?;
        self.ensure_no_pending_update(id)?;
        let mut spec = stored.clone();
        if let Some(rootfs) = rootfs {
            spec.rootfs = Some(rootfs);
        }
        firemage_errors::ensure_valid!(
            !spec.kind().is_job() || matches!(spec.rootfs, Some(Asset::Oci { .. })),
            "Job base refresh requires an OCI image"
        );
        spec.validate()?;
        self.ensure_isolation_policy(&spec)?;
        self.validate_dependencies(owner, &spec).await?;
        let mut asset = spec.rootfs.clone().expected(
            firemage_errors::Kind::Invalid,
            "rootfs required for rebuild",
        )?;
        // Local images pass the same root checks as a first materialization.
        if let Asset::Local { path } = &mut asset {
            let roots = self.config.local_asset_roots.as_deref().unwrap_or_default();
            *path = crate::isolation::ensure_allowed_path(path, roots, true)?;
            firemage_runtime_host_checks::ensure_trusted_path(path)?;
        }
        let directory = self.directory(id);
        tokio::fs::create_dir_all(&directory).await?;
        // Leftovers settle as a start would: a saved rebuild that never swapped finishes.
        self.settle_rebuild(&row, &stored).await?;
        let kind = if spec.kind().is_job() {
            VmMaintenanceKind::RefreshBase
        } else {
            VmMaintenanceKind::Rebuild
        };
        let mut operation = self.begin_maintenance(id, kind)?;
        tracing::info!(maintenance = ?kind, "building the replacement root disk");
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
            operation.finish(&built)?;
        }
        built.map(|()| (spec, base, operation))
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
        firemage_errors::ensure_state!(
            self.is_vm_stopped(row).await,
            "stop the VM before rebuilding its root disk"
        );
        self.ensure_stopped_process(row).await
    }
}
