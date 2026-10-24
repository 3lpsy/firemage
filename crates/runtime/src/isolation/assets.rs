use crate::Runtime;
use anyhow::Context;
use firemage_wire::{IsolationMode, VmSpec};
use std::path::{Path, PathBuf};
impl Runtime {
    pub(crate) async fn materialize_assets(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.refresh_attachment_sources(row, spec).await?;
        self.settle_rebuild(row, spec).await?;
        self.ensure_isolation_policy(spec)?;
        self.ensure_workload_init(&row.id, spec)?;
        self.ensure_web_terminal_init(&row.id, spec)?;
        self.ensure_mount_init(&row.id, spec)?;
        let mut resolved = spec.clone();
        let directory = self.directory(&row.id);
        let rootfs_exists = directory.join("rootfs.ext4").exists();
        for asset in resolved
            .rootfs
            .iter_mut()
            .filter(|_| !rootfs_exists)
            .chain(resolved.initrd.iter_mut())
            .chain(
                resolved
                    .drives
                    .iter_mut()
                    .filter(|drive| !directory.join(format!("drive-{}.img", drive.id)).exists())
                    .map(|drive| &mut drive.asset),
            )
        {
            if let firemage_wire::Asset::Local { path } = asset {
                *path = super::ensure_allowed_path(
                    path,
                    self.config.local_asset_roots.as_deref().unwrap_or_default(),
                    true,
                )?;
                super::ensure_trusted_path(path)?;
            }
        }
        let spec = &resolved;
        self.validate_dependencies(&row.owner_id, spec).await?;
        let dir = self.directory(&row.id);
        tokio::fs::create_dir_all(&dir).await?;
        let kernel = spec
            .kernel
            .as_ref()
            .context("kernel required for prepare/start")?;
        {
            let _guard = self.lock("kernels").await;
            let name = self.kernel_name(kernel)?;
            let catalog = firemage_kernels::Catalog::open(&self.config.kernel_dir())?;
            let destination = dir.join("kernel");
            crate::spawn_blocking_operation(move || catalog.copy(&name, &destination)).await??;
        }
        if !dir.join("rootfs.ext4").exists() {
            Box::pin(
                self.materialize_asset(
                    row,
                    spec.rootfs
                        .as_ref()
                        .context("rootfs required for prepare/start")?,
                    &dir.join("rootfs.ext4"),
                    spec.workload
                        .as_ref()
                        .and_then(|workload| workload.command.as_deref()),
                ),
            )
            .await?;
            if matches!(spec.rootfs, Some(firemage_wire::Asset::Oci { .. })) {
                tokio::fs::write(
                    dir.join("oci-init-version"),
                    firemage_assets::OCI_INIT_VERSION,
                )
                .await?;
            }
        }
        if let Some(initrd) = &spec.initrd {
            Box::pin(self.materialize_asset(row, initrd, &dir.join("initrd"), None)).await?;
        }
        for drive in &spec.drives {
            let path = dir.join(format!("drive-{}.img", drive.id));
            if !path.exists() {
                Box::pin(self.materialize_asset(row, &drive.asset, &path, None)).await?;
            }
        }
        self.ensure_volumes(&row.id, spec).await?;
        let gateway_mac = spec
            .network
            .as_ref()
            .map(|_| firemage_network::tap_mac(&row.id))
            .transpose()?;
        let hardware = self
            .hardware_environment(&row.owner_id, &row.id, spec)
            .await?;
        let (files, userdata) = self
            .seed_files_with_network(&row.owner_id, spec, gateway_mac.as_deref(), &hardware)
            .await?;
        self.ensure_live_update_active(&row.id)?;
        firemage_assets::seed(
            &files,
            userdata.as_deref(),
            &dir,
            self.config.seed_max_bytes(),
        )
        .await?;
        if self.is_restricted_network(&row.owner_id, spec).await? {
            tokio::fs::write(
                dir.join("egress-bootstrap"),
                spec.egress_http_port.to_string(),
            )
            .await?;
        }
        // The boot already carries these values, so its first sync has nothing to push.
        self.seed_guest_environment(&row.id, hardware);
        Ok(())
    }
    pub(crate) async fn ensure_prepared_assets(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let mut required = vec!["kernel".to_owned(), "rootfs.ext4".to_owned()];
        if spec.initrd.is_some() {
            required.push("initrd".into());
        }
        if !spec.files.is_empty()
            || !spec.attachments.is_empty()
            || !spec.secret_attachments.is_empty()
            || spec.is_userdata_configured()
            || !spec.environment.is_empty()
            || spec.network.is_some()
            || spec.is_managed_oci()
            || spec.is_guest_agent_enabled()
        {
            required.push("seed.ext4".into());
        }
        required.extend(
            spec.drives
                .iter()
                .map(|drive| format!("drive-{}.img", drive.id)),
        );
        required.extend(spec.volumes.iter().map(firemage_wire::Volume::file_name));
        for name in required {
            let metadata = tokio::fs::symlink_metadata(self.directory(&row.id).join(&name))
                .await
                .with_context(|| {
                    format!("snapshot restore requires the original prepared {name}")
                })?;
            anyhow::ensure!(
                metadata.is_file(),
                "snapshot restore requires a regular prepared asset: {name}"
            );
        }
        Ok(())
    }
    /// Path Firecracker opens for a staged asset: jails see hard links under /resources.
    pub(crate) fn resource_location(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        name: &str,
    ) -> PathBuf {
        if spec.security.mode == IsolationMode::Jailed {
            Path::new("/resources").join(name)
        } else {
            self.directory(&row.id).join(name)
        }
    }
    /// Stages a VM-directory asset for the VMM, hard-linking it into the jail when required.
    pub(crate) async fn resource_path(
        &self,
        row: &firemage_orm::vms::Model,
        name: &str,
        writable: bool,
    ) -> anyhow::Result<PathBuf> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let source = self.directory(&row.id).join(name);
        self.resource_path_from(row, &spec, &source, name, writable)
            .await
    }
    /// Stages `source` (a VM-dir asset or a run clone) under the jail name `name`.
    pub(crate) async fn resource_path_from(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        source: &Path,
        name: &str,
        writable: bool,
    ) -> anyhow::Result<PathBuf> {
        if spec.security.mode != IsolationMode::Jailed {
            return Ok(source.to_path_buf());
        }
        let destination = self.jail_root(row).join("resources").join(name);
        if destination.exists() {
            tokio::fs::remove_file(&destination).await?;
        }
        anyhow::ensure!(
            tokio::fs::symlink_metadata(source).await?.is_file(),
            "VM asset must be a regular file"
        );
        tokio::fs::hard_link(source, &destination)
            .await
            .context("jail resources must share the VM data filesystem")?;
        let (uid, gid, mode) = resource_owner(self.jail_uid(&row.id)?, writable);
        super::own_as(&destination, uid, gid, mode)?;
        Ok(self.resource_location(row, spec, name))
    }
    pub(crate) async fn jail_file_limit(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<u64> {
        let mut sizes = Vec::new();
        for name in super::writable_disks(spec) {
            sizes.push(
                tokio::fs::metadata(self.directory(&row.id).join(name))
                    .await?
                    .len(),
            );
        }
        super::file_limit(spec, sizes, self.config.serial_max_bytes())
    }
}

/// Owner, group and mode for a staged jail resource. Read-only files stay root-owned so an
/// escaped VMM cannot `chmod` them writable; it reads them through its group.
pub(super) fn resource_owner(jail_uid: u32, writable: bool) -> (u32, u32, u32) {
    if writable {
        (jail_uid, jail_uid, 0o600)
    } else {
        (0, jail_uid, 0o440)
    }
}
