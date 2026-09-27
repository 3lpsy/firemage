use crate::Runtime;
use firemage_wire::{Vm, VmSpec};
impl Runtime {
    pub async fn update(&self, owner: &str, id: &str, mut spec: VmSpec) -> anyhow::Result<Vm> {
        let _catalog = self.lock("egress-catalog").await;
        let _guard = self.lock(id).await;
        let _asset_guard = self.lock("file-assets").await;
        let _kernel_guard = self.lock("kernels").await;
        self.normalize_kernel(&mut spec)?;
        self.ensure_isolation_policy(&spec)?;
        self.ensure_shell_socket_fits(&spec)?;
        let _network_guard = self.lock("networks").await;
        self.normalize_network(owner, &mut spec).await?;
        self.validate_dependencies(owner, &spec).await?;
        let row = self
            .refresh(firemage_queries::vm(&self.db, owner, id).await?)
            .await?;
        anyhow::ensure!(
            matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                && !self.children.lock().await.contains_key(id),
            "stop VM before editing its configuration"
        );
        let previous: VmSpec = serde_json::from_str(&row.spec)?;
        self.ensure_workload_init(id, &spec)?;
        self.ensure_web_terminal_init(id, &spec)?;
        anyhow::ensure!(
            previous.socket == spec.socket && previous.security.mode == spec.security.mode,
            "attached socket or isolation mode cannot be changed; define a new VM"
        );
        if let Some(network) = &spec.network {
            self.ensure_network_address_available(owner, network, Some(id))
                .await?;
        }
        // A Job regenerates its base on the next start, so its disks may change; stamping the
        // current base first makes that regeneration happen instead of adopting the old disk.
        if spec.kind().is_job() {
            self.ensure_base_stamp(id, &previous)?;
        } else if self.directory(id).join("rootfs.ext4").try_exists()? {
            anyhow::ensure!(
                serde_json::to_value(&previous.rootfs)? == serde_json::to_value(&spec.rootfs)?,
                "existing VM rootfs cannot be replaced; define a new VM to change it"
            );
        }
        let drive_ids: std::collections::HashSet<_> = previous
            .drives
            .iter()
            .chain(&spec.drives)
            .map(|drive| &drive.id)
            .collect();
        for drive_id in drive_ids {
            if !spec.kind().is_job()
                && self
                    .directory(id)
                    .join(format!("drive-{drive_id}.img"))
                    .try_exists()?
            {
                let old = previous.drives.iter().find(|drive| &drive.id == drive_id);
                let new = spec.drives.iter().find(|drive| &drive.id == drive_id);
                anyhow::ensure!(
                    old.is_some()
                        && new.is_some()
                        && serde_json::to_value(old)? == serde_json::to_value(new)?,
                    "existing VM drive {drive_id} cannot be replaced or removed; define a new VM to change it"
                );
            }
        }
        self.normalize_egress(owner, &mut spec).await?;
        spec.normalize_kind();
        crate::view(
            firemage_queries::update_vm_spec(
                &self.db,
                row,
                spec.name.clone(),
                serde_json::to_string(&spec)?,
            )
            .await?,
        )
    }
}

#[cfg(test)]
#[path = "edit/tests.rs"]
mod tests;
