use crate::Runtime;
use firemage_mount_types::MountDiagnostics;
use firemage_wire::VmSpec;

impl Runtime {
    pub async fn vm_mount_diagnostics(
        &self,
        owner: &str,
        vm: &str,
        mount: &str,
    ) -> anyhow::Result<MountDiagnostics> {
        firemage_wire::ensure_asset_id(owner)?;
        firemage_wire::ensure_asset_id(vm)?;
        firemage_wire::ensure_asset_id(mount)?;
        let before = self
            .ensure_mount_diagnostics_access(owner, vm, mount)
            .await?;
        let path = self
            .config
            .data_dir()
            .join("mount-diagnostics")
            .join(mount)
            .join(format!("{vm}.json"));
        let identity = mount.to_owned();
        let mut value =
            crate::mount_status::blocking::read(move || super::store::read(&path, &identity))
                .await?;
        let mut watch = super::watch::pending(&value, None);
        if let Ok(client) = self.mount_worker_client(mount).await
            && let Ok(status) =
                crate::mount_status::blocking::read(move || Ok(client.status()?)).await
            && let Some(snapshot) = status.diagnostics.get(vm)
        {
            snapshot.ensure_valid().map_err(anyhow::Error::msg)?;
            super::store::merge(&mut value, snapshot);
            watch = super::watch::pending(&value, Some(snapshot));
        }
        let after = self
            .ensure_mount_diagnostics_access(owner, vm, mount)
            .await?;
        firemage_errors::ensure_state!(
            before == after,
            "mount attachment changed while reading diagnostics"
        );
        if let Some(watch) = watch {
            self.register_mount_issue_watches(mount, vec![(vm.to_owned(), watch)])
                .await;
        }
        Ok(super::presentation::public_diagnostics(value))
    }

    async fn ensure_mount_diagnostics_access(
        &self,
        owner: &str,
        vm: &str,
        mount: &str,
    ) -> anyhow::Result<String> {
        let row = firemage_queries::vm(&self.db, owner, vm).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let attachment = spec
            .mounts
            .iter()
            .find(|attachment| attachment.mount_id == mount)
            .ok_or_else(|| firemage_errors::invalid!("mount is not attached to this VM"))?;
        self.ensure_mount_access_current(owner, mount)?;
        let grant = firemage_queries::mount_for_use(
            &self.db,
            owner,
            mount,
            attachment.direction != firemage_mount_types::Direction::HostToVm,
        )
        .await?;
        Ok(format!("{}:{}", row.spec, grant.spec))
    }
}
