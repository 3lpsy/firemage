use super::{compatibility, restore_files::DiskSwap};
use crate::{Runtime, view};
use anyhow::Context;
use firemage_firecracker::Firecracker;
use firemage_vm_log_layer::vm_span;
use firemage_wire::{SnapshotManifest, Vm, VmSpec};
use serde_json::{Value, json};
use tracing::Instrument;

impl Runtime {
    pub async fn restore_snapshot(
        &self,
        owner: &str,
        id: &str,
        snapshot_id: &str,
    ) -> anyhow::Result<Vm> {
        self.restore_snapshot_from(owner, id, owner, snapshot_id)
            .await
    }

    pub async fn restore_snapshot_from(
        &self,
        owner: &str,
        id: &str,
        snapshot_owner: &str,
        snapshot_id: &str,
    ) -> anyhow::Result<Vm> {
        // Keep the VM lock and disk rollback alive after the requesting client disconnects.
        let runtime = self.clone();
        let (owner, id, snapshot_owner, snapshot_id) = (
            owner.to_owned(),
            id.to_owned(),
            snapshot_owner.to_owned(),
            snapshot_id.to_owned(),
        );
        let span = vm_span!(id, Snapshot, snapshot = %snapshot_id);
        let unit = firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmRestore);
        self.spawn_operation(
            unit.with_vm(&id)
                .run_result(async move {
                    let started = std::time::Instant::now();
                    let result = runtime
                        .restore_snapshot_owned(&owner, &id, &snapshot_owner, &snapshot_id)
                        .await;
                    crate::outcome::log_outcome("snapshot restore", started, &result);
                    result
                })
                .instrument(span),
        )?
        .await?
    }

    async fn restore_snapshot_owned(
        &self,
        owner: &str,
        id: &str,
        snapshot_owner: &str,
        snapshot_id: &str,
    ) -> anyhow::Result<Vm> {
        let _guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        self.ensure_maintenance_available(id, None)?;
        let row = self.refresh(row).await?;
        firemage_errors::ensure_state!(
            matches!(row.state.as_str(), "defined" | "stopped" | "failed"),
            "snapshot restore requires a stopped VM"
        );
        self.ensure_stopped_process(&row).await?;
        self.ensure_no_pending_restore(id)?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_valid!(!spec.kind().is_job(), "snapshots require a Persistent VM");
        firemage_errors::ensure_valid!(
            spec.volumes.is_empty(),
            "library snapshots cannot restore onto a VM with volumes"
        );
        self.ensure_restore_admission(&row, &spec).await?;
        let directory = self.directory(id);
        tokio::fs::create_dir_all(&directory).await?;
        let stage = tempfile::Builder::new()
            .prefix("restore-stage-")
            .tempdir_in(&directory)?;
        let mut manifest = {
            let _catalog_guard = self.lock("snapshot-library").await;
            self.verified_snapshot(snapshot_owner, snapshot_id, stage.path())
                .await?
        };
        self.apply_snapshot_route_migration(snapshot_owner, snapshot_id, &mut manifest)
            .await?;
        compatibility::ensure_target(&manifest, &spec)?;
        self.ensure_snapshot_network(owner, &manifest, &spec)
            .await?;
        self.ensure_mount_snapshot_file(&spec, &stage.path().join("guest-boot.json"))?;
        let _resize = firemage_assets::lock_ext4_resize(&directory.join("rootfs.ext4"))?;
        let mut swap = DiskSwap::install(&directory, stage.path(), &manifest)?;
        tracing::debug!(
            vm = id,
            files = manifest.files.len(),
            "snapshot verified and disks swapped in"
        );
        let attempt = async {
            self.mounts_preflight(owner, id, &spec).await?;
            self.ensure_mounts_frozen(id, &spec)?;
            let starting = self.set_state(row.clone(), "starting", None, None).await?;
            super::preserve_diagnostics(&directory)?;
            self.launch_snapshot_with_assets(&starting, &launch_spec(&manifest.spec, &spec)).await?;
            let fc = Firecracker::new(std::path::Path::new(&row.socket))?;
            let version = fc.call("GET", "/version", Value::Null).await?;
            compatibility::ensure_firecracker(&manifest, &version)?;
            let mut overrides = Vec::new();
            if let Some(net) = &spec.network {
                let gateway_mac = manifest.gateway_mac.as_deref().context("missing snapshot gateway MAC")?;
                let tap = self.network_tap(&starting, net, &spec.monitoring, Some(gateway_mac)).await?;
                overrides.push(json!({"iface_id":"eth0","host_dev_name":tap}));
            }
            let (state, memory) = self.snapshot_import(&starting,
                stage.path().join("state.bin").to_str().context("invalid snapshot path")?,
                stage.path().join("memory.bin").to_str().context("invalid memory path")?).await?;
            let mut load = json!({"snapshot_path":state,"mem_backend":{"backend_type":"File","backend_path":memory},"resume_vm":false,"network_overrides":overrides});
            if self.is_recorded_vsock(id, &spec)? { load["vsock_override"] = json!({"uds_path": self.shell_device_path(&starting, &spec)}); }
            crate::snapshot::load_snapshot(&fc, load).await?;
            let actual = compatibility::ensure_devices(&fc, &spec, self.is_recorded_vsock(id, &spec)?).await?;
            let disks = actual["drives"].as_array().context("missing restored disks")?;
            anyhow::ensure!(disks.iter().any(|drive| drive["drive_id"] == "seed") == manifest.files.contains_key("seed.ext4"), "restored seed device differs from snapshot bundle");
            if spec.network.is_some() {
                anyhow::ensure!(actual["network-interfaces"][0]["host_dev_name"] == firemage_network::identifiers(id)?.0, "restored network did not use assigned TAP");
            }
            crate::snapshot_restore::reseed_metadata(&fc, &spec).await?;
            if fc.state().await? != "Paused" { return Err(firemage_errors::upstream!("snapshot did not restore paused")); }
            self.ensure_jail_process(&starting, true).await?;
            self.adopt_restored_guest_boot(&starting).await?;
            let current = firemage_queries::vm(&self.db, owner, id).await?;
            let pid = current.pid;
            let vm = view(self.set_state(current, "paused", None, pid).await?)?;
            swap.commit().context("committing restored disks")?;
            anyhow::Ok(vm)
        }.await;
        match attempt {
            Ok(vm) => Ok(vm),
            Err(error) => {
                let current = firemage_queries::vm(&self.db, owner, id)
                    .await
                    .unwrap_or_else(|_| row.clone());
                // Nothing launched: the rolled-back VM keeps its prior state.
                let launched = current.pid.is_some() || self.children.lock().await.contains_key(id);
                if launched {
                    crate::lifecycle_failure::log_vmm_stderr(id, &directory);
                }
                let stopped = self.stop_process(&current).await.is_ok();
                if stopped {
                    self.unregister_egress(id).await;
                    if spec.network.is_some() {
                        let _ = self.netmon().teardown_network(id).await;
                    }
                    let _ = self.cleanup_cgroup(&current).await;
                    if !swap.is_committed()
                        && let Err(rollback) = swap.rollback()
                    {
                        tracing::error!(vm = id, error = %rollback, "snapshot restore disk rollback failed");
                        self.set_state(
                            current,
                            "unknown",
                            Some(format!("{error}; resource rollback failed: {rollback}")),
                            None,
                        )
                        .await?;
                        anyhow::bail!("{error}; resource rollback failed: {rollback}");
                    }
                }
                let retained_pid = if stopped { None } else { current.pid };
                let state = match (stopped, launched) {
                    (false, _) => "unknown",
                    (true, true) => "failed",
                    (true, false) => row.state.as_str(),
                };
                self.set_state(current, state, Some(error.to_string()), retained_pid)
                    .await?;
                if stopped {
                    tracing::warn!(vm = id, launched, "snapshot restore rolled back");
                } else {
                    tracing::error!(vm = id, backup = %swap.backup.display(), "snapshot restore could not stop the VMM; original disks retained");
                    anyhow::bail!(
                        "{error}; process cleanup failed, original resources retained at {}",
                        swap.backup.display()
                    );
                }
                Err(error)
            }
        }
    }
}

/// The snapshot's device layout under the target VM's jail and cgroup limits and terminal.
pub(super) fn launch_spec(snapshot: &VmSpec, target: &VmSpec) -> VmSpec {
    let mut spec = snapshot.clone();
    spec.security = target.security.clone();
    spec.terminal = target.terminal;
    spec.guest_agent = target.guest_agent;
    spec
}

impl Runtime {
    pub(super) async fn ensure_snapshot_network(
        &self,
        owner: &str,
        manifest: &SnapshotManifest,
        target: &VmSpec,
    ) -> anyhow::Result<()> {
        if let Some(network) = &manifest.network {
            let attachment = target.network.as_ref().context("missing target network")?;
            let current = firemage_queries::network(&self.db, owner, &attachment.network).await?;
            let current: firemage_wire::NetworkSpec = serde_json::from_str(&current.spec)?;
            firemage_errors::ensure_state!(
                current.is_same_topology(network)
                    && serde_json::to_value(&current.policy)?
                        == serde_json::to_value(&network.policy)?,
                "target network subnet, gateway or policy differs from the snapshot"
            );
        }
        Ok(())
    }
}
