use super::outcome::{VmRevisionConflict, log_edit};
use super::{Defer, EditMode, VmEdit, VmUpdateDeferred};
use crate::Runtime;
use crate::state_lock::StateLock;
use firemage_vm_log_layer::vm_span;
use firemage_wire::{Vm, VmSpec};
use tracing::Instrument;

impl Runtime {
    pub async fn update(&self, owner: &str, id: &str, spec: VmSpec) -> anyhow::Result<Vm> {
        self.update_if_match(owner, id, spec, None).await
    }
    pub async fn update_if_match(
        &self,
        owner: &str,
        id: &str,
        spec: VmSpec,
        revision: Option<&str>,
    ) -> anyhow::Result<Vm> {
        let edit = self
            .edit_locked(owner, id, spec, revision, EditMode::Save)
            .await?;
        Ok(edit.vm)
    }
    pub(super) async fn edit_locked(
        &self,
        owner: &str,
        id: &str,
        spec: VmSpec,
        revision: Option<&str>,
        mode: EditMode,
    ) -> anyhow::Result<VmEdit> {
        // Client disconnects cannot abandon a frozen workload or release mutation locks early.
        let runtime = self.clone();
        let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmEdit)
            .with_vm(id);
        let (owner, id, revision) = (owner.to_owned(), id.to_owned(), revision.map(str::to_owned));
        crate::spawn_operation(unit.run_result(async move {
            let _credentials = runtime.lock("managed-identities").await;
            let _catalog = runtime.lock("egress-catalog").await;
            let _services = runtime.lock("service-maps").await;
            let _mounts = runtime.lock("mount-catalog").await;
            let _vm = runtime.lock(&id).await;
            runtime
                .update_checked(&owner, &id, spec, revision.as_deref(), mode)
                .await
        }))
        .await?
    }
    pub(crate) async fn update_locked(
        &self,
        owner: &str,
        id: &str,
        spec: VmSpec,
    ) -> anyhow::Result<Vm> {
        let edit = self
            .update_checked(owner, id, spec, None, EditMode::Save)
            .await?;
        Ok(edit.vm)
    }
    pub async fn update_monitoring(
        &self,
        owner: &str,
        id: &str,
        monitoring: firemage_wire::MonitoringSpec,
    ) -> anyhow::Result<Vm> {
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        crate::spawn_operation(async move {
            let _credentials = runtime.lock("managed-identities").await;
            let _catalog = runtime.lock("egress-catalog").await;
            let _vm = runtime.lock(&id).await;
            let row = firemage_queries::vm(&runtime.db, &owner, &id).await?;
            let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
            spec.monitoring = monitoring;
            let edit = runtime
                .update_checked(&owner, &id, spec, None, EditMode::Monitoring)
                .await?;
            Ok(edit.vm)
        })
        .await?
    }
    /// Applies one configuration edit inside VM `id`'s log scope and logs how it ended.
    pub(crate) async fn update_checked(
        &self,
        owner: &str,
        id: &str,
        spec: VmSpec,
        revision: Option<&str>,
        mode: EditMode,
    ) -> anyhow::Result<VmEdit> {
        let span = vm_span!(id, Config, mode = ?mode);
        async {
            let started = std::time::Instant::now();
            let result = self
                .update_checked_inner(owner, id, spec, revision, mode)
                .await;
            log_edit(started, &result);
            result
        }
        .instrument(span)
        .await
    }
    // Choose offline persistence or a journaled live update after ownership, revision and state checks.
    async fn update_checked_inner(
        &self,
        owner: &str,
        id: &str,
        mut spec: VmSpec,
        revision: Option<&str>,
        mode: EditMode,
    ) -> anyhow::Result<VmEdit> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let _admission = self.begin_live_update(id).or_defer(&[])?;
        self.ensure_no_pending_update(id).or_defer(&[])?;
        let previous: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_valid!(
            previous.egress_policies.len() <= 1 || spec.egress_policies.is_explicit_list(),
            "this VM has multiple egress policies; use a client that sends egress_policies explicitly"
        );
        if let Some(revision) = revision
            && firemage_wire::vm_spec_revision(&previous)? != revision.trim_matches('"')
        {
            return Err(VmRevisionConflict.into());
        }
        let row = self.refresh_for_edit(row).await?;
        self.ensure_live_update_active(id).or_defer(&[])?;
        let catalogs = self.normalize_vm_edit(owner, &row, &mut spec).await?;
        let imported = catalogs.imported_egress.clone();
        let saved = self
            .save_edit(id, row, previous, spec, catalogs, mode)
            .await;
        if saved.is_err() {
            self.discard_imported_egress(owner, imported).await;
        }
        saved
    }
    // Everything after normalization; a failure here leaves the edit unsaved.
    async fn save_edit(
        &self,
        id: &str,
        row: firemage_orm::vms::Model,
        previous: VmSpec,
        spec: VmSpec,
        catalogs: super::validate::EditGuards,
        mode: EditMode,
    ) -> anyhow::Result<VmEdit> {
        self.ensure_live_update_active(id).or_defer(&[])?;
        let mut fields = firemage_wire::vm_changed_fields(&previous, &spec)?;
        if self.is_egress_recovery_pending(&row)
            && !fields
                .iter()
                .any(|f| f.field.starts_with("egress") || f.field == "socks_listener")
        {
            fields.push(firemage_wire::VmChangedField {
                field: "egress_policies".into(),
                requires_restart: false,
            });
        }
        if mode == EditMode::Monitoring && !fields.iter().any(|f| f.field == "monitoring") {
            fields.push(firemage_wire::VmChangedField {
                field: "monitoring".into(),
                requires_restart: false,
            });
        }
        let names: Vec<String> = fields.iter().map(|f| f.field.clone()).collect();
        let edit = |vm, live| VmEdit {
            vm,
            fields: names.clone(),
            live,
        };
        // A converge writes nothing unchanged, so a failed VM keeps its state and error.
        if mode == EditMode::Converge && fields.is_empty() {
            return Ok(edit(crate::view(row)?, false));
        }
        self.ensure_shutdown_not_pending(&row).or_defer(&fields)?;
        if self.is_vm_stopped(&row).await {
            self.ensure_workload_init(id, &spec)?;
            self.ensure_web_terminal_init(id, &spec)?;
            let row = firemage_queries::update_vm_spec(
                &self.db,
                row,
                spec.name.clone(),
                serde_json::to_string(&spec)?,
            )
            .await?;
            return Ok(edit(crate::view(row)?, false));
        }
        // Live edits cannot change boot dependencies or network identity; monitoring re-locks networks.
        drop(catalogs);
        if !matches!(row.state.as_str(), "running" | "paused" | "ready") {
            return Err(VmUpdateDeferred::error(
                &fields,
                "VM state must settle before editing configuration",
            ));
        }
        super::validate::ensure_live_fields(&fields)?;
        if fields.is_empty() {
            return Ok(edit(crate::view(row)?, false));
        }
        // Spec-only fields: nothing in the guest or host changes, so no journal is needed.
        if fields.iter().all(|field| {
            matches!(
                field.field.as_str(),
                "name" | "description" | "keep_latest" | "mounts.startup" | "rootfs.registry.auth"
            )
        }) {
            self.ensure_live_update_active(id).or_defer(&fields)?;
            let row = firemage_queries::update_vm_spec_live(
                &self.db,
                row,
                spec.name.clone(),
                serde_json::to_string(&spec)?,
            )
            .await?;
            return Ok(edit(crate::view(row)?, true));
        }
        self.live_mounts.lock_checked("live mount updates")?.insert(
            id.into(),
            previous
                .mounts
                .iter()
                .chain(&spec.mounts)
                .map(|binding| binding.mount_id.clone())
                .collect(),
        );
        let result = async {
            self.ensure_live_update_active(id).or_defer(&fields)?;
            let token = self.live_update_token(id);
            tokio::select! {
                result = self.preflight_live_edit(&row, &spec, &fields) => result?,
                _ = token.cancelled() => return Err(VmUpdateDeferred::error(&fields, "live update cancelled before applying configuration")),
            }
            self.ensure_live_update_active(id).or_defer(&fields)?;
            let mut journal = self.new_update_journal(&row, &previous, &spec, names.clone()).await?;
            journal.force_monitoring = mode == EditMode::Monitoring;
            self.apply_live_edit(row, &previous, &spec, &mut journal).await
        }.await;
        self.live_updates.lock_checked("live updates")?.remove(id);
        self.live_mounts
            .lock_checked("live mount updates")?
            .remove(id);
        Ok(edit(result?, true))
    }
}
