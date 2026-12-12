use crate::Runtime;
use firemage_firecracker::Firecracker;
use firemage_vm_log_layer::{VmLogSource, vm_span};
use firemage_wire::{Vm, VmAction, VmSpec};
use serde_json::json;
use tracing::Instrument;

mod completion;
mod start_pending;
mod unit;

use unit::unit_of;

impl Runtime {
    pub async fn action(&self, owner: &str, id: &str, action: VmAction) -> anyhow::Result<Vm> {
        let source = match action {
            VmAction::Start { .. } | VmAction::Prepare | VmAction::Launch => VmLogSource::Boot,
            VmAction::Rebuild { .. } => VmLogSource::Disk,
            VmAction::Snapshot { .. }
            | VmAction::Restore { .. }
            | VmAction::Pause
            | VmAction::Resume => VmLogSource::Snapshot,
            VmAction::Metadata { .. } => VmLogSource::Config,
            _ => VmLogSource::Lifecycle,
        };
        // The VM lock and revocation cleanup outlive a disconnected API client.
        let span = tracing::info_span!(
            "vm",
            vm = id,
            action = action.label(),
            log_source = source.as_str()
        );
        tracing::debug!(parent: &span, "vm action requested");
        if let VmAction::Rebuild { rootfs, start } = action {
            // Boxed like the spawned arm: inlining these deep futures overflows callers' layouts.
            return Box::pin(self.rebuild_vm_with_start(owner, id, rootfs, None, start))
                .instrument(span)
                .await;
        }
        let unit = firemage_trace_context::Unit::new(unit_of(&action)).with_vm(id);
        if matches!(action, VmAction::Restart) {
            let restarted = unit.run_result(self.restart_vm(owner, id));
            return Box::pin(restarted).instrument(span).await;
        }
        let (runtime, owner, id) = (self.clone(), owner.to_owned(), id.to_owned());
        // The unit runs in the task, so it spans the work even after a client disconnects.
        self.spawn_operation(
            unit.run_result(async move {
                match action {
                    VmAction::Stop => runtime.stop_action(&owner, &id).await,
                    VmAction::StopRun { run_id } => {
                        runtime.stop_run_action(&owner, &id, &run_id).await
                    }
                    action => Box::pin(runtime.action_inner(&owner, &id, action, None)).await,
                }
            })
            .instrument(span),
        )?
        .await?
    }

    pub(crate) async fn action_inner(
        &self,
        owner: &str,
        id: &str,
        action: VmAction,
        maintenance: Option<(&str, &str)>,
    ) -> anyhow::Result<Vm> {
        if matches!(action, VmAction::Refresh) {
            firemage_queries::vm(&self.db, owner, id).await?;
            let _catalog = self.lock("egress-catalog").await;
            let _services = self.lock("service-maps").await;
            let _mounts = self.lock("mount-catalog").await;
            self.recover_catalog_updates().await?;
            self.recover_vm_egress(owner, id).await?;
        }
        let _guard = self.lock(id).await;
        let _refresh_admission = if matches!(action, VmAction::Prepare | VmAction::Start { .. }) {
            Some(self.begin_live_update(id)?)
        } else {
            None
        };
        let mut row = firemage_queries::vm(&self.db, owner, id).await?;
        if !matches!(action, VmAction::Refresh) {
            self.ensure_maintenance_available(id, maintenance.map(|own| own.0))?;
        }
        if matches!(action, VmAction::Start { .. })
            && let Some((_, revision)) = maintenance
        {
            let spec = serde_json::from_str(&row.spec)?;
            if firemage_wire::vm_spec_revision(&spec)? != revision {
                return Err(crate::edit::VmRevisionConflict.into());
            }
        }
        if !matches!(action, VmAction::Refresh | VmAction::Pause) {
            self.ensure_no_pending_restore(id)?;
        }
        if matches!(action, VmAction::Refresh) {
            row = self.refresh(row).await?;
            // A host conflict may revoke a listener without changing the live VM state.
            if row.state == "running"
                && !self.is_egress_recovery_pending(&row)
                && self.update_journal(id)?.is_none()
            {
                self.services_vm_started(&row).await?;
            }
            return self.view_current(row);
        }
        if matches!(action, VmAction::Shutdown)
            && self.shutdown_operation(&row)?.is_some()
            && self.is_process_stopped(&row).await?
        {
            return self.view_current(self.record_stopped(row).await?);
        }
        if !matches!(action, VmAction::Shutdown) {
            self.ensure_shutdown_not_pending(&row)?;
        }
        if self.is_start_pending(&row).await? {
            row = self.refresh(row).await?;
            return Err(firemage_errors::conflict!(
                "previous Start did not complete; recovered VM is {}",
                row.state
            ));
        }
        if matches!(
            action,
            VmAction::Launch | VmAction::Prepare | VmAction::Start { .. }
        ) {
            row = self.refresh(row).await?;
        }
        let fc = Firecracker::new(std::path::Path::new(&row.socket))?;
        let label = action.label();
        let transition = match action {
            VmAction::Pause => Some("pause"),
            VmAction::Resume => Some("resume"),
            _ => None,
        };
        let mut started_run_id = None;
        // A start nested in a rebuild or restart still belongs to the boot source.
        let boot = matches!(
            action,
            VmAction::Launch | VmAction::Prepare | VmAction::Start { .. }
        )
        .then(|| vm_span!(id, Boot));
        // Boxed so the instrumented body is not copied whole through this frame.
        let result = Box::pin(async {
            match action {
                VmAction::Launch | VmAction::Prepare | VmAction::Start { .. } => {
                    let is_start = matches!(action, VmAction::Start { .. });
                    let is_launch = matches!(action, VmAction::Launch);
                    let overrides = match action { VmAction::Start { overrides } => overrides, _ => None };
                    firemage_errors::ensure_state!(matches!(row.state.as_str(),"defined"|"stopped"|"failed") || (is_start && row.state == "ready"), "VM cannot launch from {}",row.state);
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    self.ensure_isolation_policy(&spec)?;
                    self.hardware().ensure_hardware_spec(id, owner, &spec).await?;
                    if spec.kind().is_job() {
                        firemage_errors::ensure_valid!(is_start, "Job VMs run only through start");
                        started_run_id = Some(self.start_job(&mut row, &fc, &spec, overrides).await?);
                        return Ok("running");
                    }
                    firemage_errors::ensure_valid!(overrides.is_none(), "run overrides require a Job VM");
                    firemage_errors::ensure_valid!(!is_launch || spec.security.mode != firemage_wire::IsolationMode::Jailed, "jailed VMs require prepare or start; manual launch requires trusted mode");
                    firemage_errors::ensure_valid!(!is_launch || spec.mounts.is_empty(), "mounted VMs require prepare or start");
                    firemage_errors::ensure_valid!(!is_launch || !self.is_restricted_network(owner, &spec).await?, "Firemage-only VMs require prepare or start");
                    self.mounts_preflight(owner, id, &spec).await?;
                    self.services_preflight(owner, &spec).await?;
                    let disks = self.persistent_disks(&row.id, &spec);
                    if row.state == "ready" && spec.is_asset_refresh_required() {
                        firemage_errors::ensure_valid!(spec.socket.is_none(), "refresh on ready start is unsupported for an externally managed Firecracker socket");
                        self.stop_process(&row).await?;
                        row = self.set_state(row.clone(), "stopped", None, None).await?;
                    }
                    if row.state != "ready" {
                        row = self.set_state(row.clone(),"starting",None,None).await?;
                        if !is_launch { self.materialize_assets(&row, &spec).await?; }
                        self.launch_process(&row, &spec, &disks, false).await?;
                        if !is_launch { self.ensure_live_update_active(id)?; self.prepare(&row,&fc,&spec,&disks).await?; }
                    } else if spec.security.mode == firemage_wire::IsolationMode::Trusted && spec.socket.is_none() && self.is_preparation_required(&fc).await? {
                        row = self.set_state(row.clone(),"starting",None,row.pid).await?;
                        self.materialize_assets(&row, &spec).await?;
                        self.prepare(&row,&fc,&spec,&disks).await?;
                    }
                    if is_start {
                        self.ensure_live_update_active(id)?;
                        if row.state != "starting" {
                            row = self.set_state(row.clone(), "starting", None, row.pid).await?;
                        }
                        fc.call("PUT","/actions",json!({"action_type":"InstanceStart"})).await?;
                        self.mounts_start(&row, &spec, crate::mounts::StartMode::Initial).await?;
                        Ok("running")
                    } else { Ok("ready") }
                },
                VmAction::Pause => { self.pause_vm(&row, &fc).await?; Ok("paused") },
                VmAction::Resume => { self.resume_vm(&row, &fc).await?; Ok("running") },
                VmAction::Shutdown => {
                    self.request_shutdown(&row, &fc).await?;
                    Ok(row.state.as_str())
                },
                VmAction::Stop | VmAction::StopRun { .. } => unreachable!(),
                VmAction::Snapshot { snapshot_path,memory_path } => {
                    self.ensure_no_pending_update(id)?;
                    ensure_persistent(&row)?;
                    self.ensure_mounts_frozen(id, &serde_json::from_str(&row.spec)?)?;
                    firemage_errors::ensure_state!(fc.state().await? == "Paused", "pause VM before snapshotting");
                    let (snapshot_path, memory_path) = self.snapshot_paths(&row, &snapshot_path, &memory_path).await?;
                    ensure_absolute(&snapshot_path)?; ensure_absolute(&memory_path)?;
                    self.snapshot_create(&row, &snapshot_path, &memory_path).await?;
                    self.record_snapshot(&row, &snapshot_path, &memory_path).await?;
                    Ok("paused")
                },
                VmAction::Restore { snapshot_path,memory_path } => {
                    ensure_persistent(&row)?;
                    firemage_errors::ensure_state!(matches!(row.state.as_str(),"defined"|"stopped"), "restore requires a fresh VMM");
                    let (snapshot_path, memory_path) = self.snapshot_paths(&row, &snapshot_path, &memory_path).await?;
                    let gateway_mac = self.ensure_snapshot(&row, &snapshot_path, &memory_path).await?;
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    self.ensure_restore_admission(&row, &spec).await?;
                    self.mounts_preflight(owner, id, &spec).await?;
                    self.services_preflight(owner, &spec).await?;
                    if !spec.mounts.is_empty() { self.record_mounts_frozen(id, &spec)?; }
                    ensure_absolute(&snapshot_path)?; ensure_absolute(&memory_path)?;
                    row = self.set_state(row.clone(),"starting",None,None).await?;
                    crate::snapshot_library::preserve_diagnostics(&self.directory(id))?;
                    self.launch_snapshot(&row).await?;
                    let spec: VmSpec = serde_json::from_str(&row.spec)?;
                    let mut overrides = Vec::new();
                    if let Some(net) = &spec.network {
                        let tap = self.network_tap(&row, net, &spec.monitoring, gateway_mac.as_deref()).await?;
                        overrides.push(json!({"iface_id":"eth0","host_dev_name":tap}));
                    }
                    let (snapshot_path, memory_path) = self.snapshot_import(&row, &snapshot_path, &memory_path).await?;
                    let mut load = json!({"snapshot_path":snapshot_path,"mem_backend":{"backend_type":"File","backend_path":memory_path},"resume_vm":false,"network_overrides":overrides});
                    if self.is_recorded_vsock(id, &spec)? { load["vsock_override"] = json!({"uds_path":self.shell_device_path(&row, &spec)}); }
                    crate::snapshot::load_snapshot(&fc, load).await?;
                    crate::snapshot_restore::reseed_metadata(&fc, &spec).await?;
                    if fc.state().await? != "Paused" { return Err(firemage_errors::upstream!("snapshot did not restore paused")); }
                    self.adopt_restored_guest_boot(&row).await?; Ok("paused")
                },
                VmAction::Metadata { value } => { let spec: VmSpec = serde_json::from_str(&row.spec)?; firemage_errors::ensure_valid!(spec.network.as_ref().is_some_and(|net| net.address.is_some()), "Native MMDS requires IPv4; use a dual-stack network for metadata."); fc.call("PUT","/mmds",value).await?; Ok(row.state.as_str()) },
                VmAction::Refresh | VmAction::Rebuild { .. } | VmAction::Restart => unreachable!(),
            }
        }).instrument(boot.unwrap_or_else(tracing::Span::current)).await;
        match result {
            Ok(state) => {
                let state = state.to_owned();
                let completed = self
                    .complete_action(row.clone(), &state, label == "start", started_run_id)
                    .await;
                if label == "start"
                    && let Err(error) = &completed
                {
                    self.record_action_failure(row, label, None, &fc, error)
                        .await?;
                }
                completed
            }
            Err(error) => {
                self.record_action_failure(row, label, transition, &fc, &error)
                    .await?;
                Err(error)
            }
        }
    }
    /// One root-disk file of a stopped Persistent VM or of a Job run (`None` = latest run).
    pub async fn output(
        &self,
        owner: &str,
        id: &str,
        path: &str,
        run: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        let _guard = self.lock(id).await;
        let (spec, disk) = self
            .readable_disk(owner, id, run, "file extraction")
            .await?;
        self.read_output(id, spec.security.mode, &disk, path).await
    }
}
fn ensure_persistent(row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
    let spec: VmSpec = serde_json::from_str(&row.spec)?;
    firemage_errors::ensure_valid!(!spec.kind().is_job(), "snapshots require a Persistent VM");
    Ok(())
}
fn ensure_absolute(path: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        std::path::Path::new(path).is_absolute() && !path.contains('\0'),
        "snapshot paths must be absolute host paths"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
