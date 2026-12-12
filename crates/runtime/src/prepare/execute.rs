use super::{PrepareInputs, ResolvedNetwork, firecracker_calls};
use crate::{Runtime, runs::RunDisks};
use firemage_firecracker::Firecracker;
use firemage_wire::VmSpec;

impl Runtime {
    pub(crate) async fn is_preparation_required(&self, fc: &Firecracker) -> anyhow::Result<bool> {
        let config = fc
            .call("GET", "/vm/config", serde_json::Value::Null)
            .await?;
        let kernel = config["boot-source"]["kernel_image_path"]
            .as_str()
            .is_some_and(|path| !path.is_empty());
        let root = config["drives"]
            .as_array()
            .is_some_and(|drives| drives.iter().any(|drive| drive["is_root_device"] == true));
        Ok(!kernel || !root)
    }
    /// Stages host resources for the VMM, then applies the resolved API calls in order.
    /// `spec` is the effective spec of this boot; assets are materialized by the caller.
    pub(crate) async fn prepare(
        &self,
        row: &firemage_orm::vms::Model,
        fc: &Firecracker,
        spec: &VmSpec,
        disks: &RunDisks,
    ) -> anyhow::Result<()> {
        let unit =
            firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmConfigure);
        let prepared = self.prepare_vmm(row, fc, spec, disks);
        unit.with_vm(&row.id).run_result(prepared).await
    }
    async fn prepare_vmm(
        &self,
        row: &firemage_orm::vms::Model,
        fc: &Firecracker,
        spec: &VmSpec,
        disks: &RunDisks,
    ) -> anyhow::Result<()> {
        spec.validate()?;
        self.validate_dependencies(&row.owner_id, spec).await?;
        self.hardware()
            .ensure_hardware_spec(&row.id, &row.owner_id, spec)
            .await?;
        let started = std::time::Instant::now();
        let inputs = self.stage_inputs(row, spec, disks).await?;
        tracing::debug!(vm = %row.id, drives = inputs.drives.len(), network = inputs.network.is_some(), "vm inputs staged");
        let calls = firecracker_calls(spec, &inputs);
        let count = calls.len();
        for call in calls {
            if let Err(error) = fc.call(&call.method, &call.path, call.body).await {
                tracing::warn!(vm = %row.id, method = %call.method, path = %call.path, error = %format_args!("{error:#}"), "firecracker configuration call failed");
                return Err(error);
            }
        }
        self.record_guest_boot(row, spec).await?;
        self.hardware()
            .adopt_guest_environment(&row.owner_id, &row.id)
            .await;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        tracing::info!(vm = %row.id, calls = count, elapsed_ms, "vm prepared");
        Ok(())
    }
    // Side effects live here: jail hard links, TAP creation and egress registration.
    async fn stage_inputs(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        disks: &RunDisks,
    ) -> anyhow::Result<PrepareInputs> {
        let dir = self.directory(&row.id);
        let mut drives = Vec::new();
        for drive in &spec.drives {
            let name = crate::runs::drive_file(&drive.id);
            let source = disks
                .drives
                .get(&drive.id)
                .cloned()
                .unwrap_or_else(|| dir.join(&name));
            let path = self
                .resource_path_from(row, spec, &source, &name, !drive.read_only)
                .await?;
            drives.push((drive.id.clone(), path, drive.read_only));
        }
        // Volumes follow user drives as writable disks of this Persistent VM.
        for volume in &spec.volumes {
            let name = volume.file_name();
            let path = self
                .resource_path_from(row, spec, &dir.join(&name), &name, true)
                .await?;
            drives.push((volume.drive_id(), path, false));
        }
        let network = if let Some(net) = &spec.network {
            let definition =
                firemage_queries::network(&self.db, &row.owner_id, &net.network).await?;
            let definition: firemage_wire::NetworkSpec = serde_json::from_str(&definition.spec)?;
            Some(ResolvedNetwork {
                attachment: net.clone(),
                mac: net.mac()?.to_owned(),
                gateway: definition.gateway,
                netmask: definition.subnet.map(|net| net.netmask()),
                tap: self.network_tap(row, net, &spec.monitoring, None).await?,
            })
        } else {
            None
        };
        Ok(PrepareInputs {
            kernel: self.resource_path(row, "kernel", false).await?,
            rootfs: self
                .resource_path_from(row, spec, &disks.root, "rootfs.ext4", true)
                .await?,
            initrd: if spec.initrd.is_some() {
                Some(self.resource_path(row, "initrd", false).await?)
            } else {
                None
            },
            seed: if dir.join("seed.ext4").exists() {
                Some(self.resource_path(row, "seed.ext4", false).await?)
            } else {
                None
            },
            drives,
            vsock: crate::guest_control::is_provisioned(spec)
                .then(|| self.shell_device_path(row, spec)),
            network,
        })
    }
}
