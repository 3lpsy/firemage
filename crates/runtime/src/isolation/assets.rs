use crate::Runtime;
use firemage_errors::ExpectedContext;
use firemage_vm_log_layer::vm_span;
use firemage_wire::VmSpec;
use tracing::Instrument;
impl Runtime {
    /// Builds every disk and file a boot needs, logged to the VM's log under disk.
    pub(crate) async fn materialize_assets(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        async {
            let started = std::time::Instant::now();
            let result = Box::pin(self.stage_assets(row, spec)).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match &result {
                Ok(()) => tracing::info!(elapsed_ms, "VM disks ready"),
                Err(error) => tracing::error!(
                    elapsed_ms,
                    error = %format_args!("{error:#}"),
                    "VM disk preparation failed"
                ),
            }
            result
        }
        .instrument(vm_span!(row.id, Disk))
        .await
    }
    async fn stage_assets(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.assets().refresh_attachment_sources(row, spec).await?;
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
                firemage_runtime_host_checks::ensure_trusted_path(path)?;
            }
        }
        let spec = &resolved;
        self.validate_dependencies(&row.owner_id, spec).await?;
        let dir = self.directory(&row.id);
        tokio::fs::create_dir_all(&dir).await?;
        let kernel = spec.kernel.as_ref().expected(
            firemage_errors::Kind::Invalid,
            "kernel required for prepare/start",
        )?;
        {
            let _guard = self.lock("kernels").await;
            let name = self.kernel_name(kernel)?;
            let catalog = firemage_kernels::Catalog::open(&self.config.kernel_dir())?;
            let destination = dir.join("kernel");
            let staged = name.clone();
            crate::spawn_blocking_operation(move || catalog.copy(&name, &destination)).await??;
            tracing::debug!(kernel = %staged, "kernel staged");
        }
        if !dir.join("rootfs.ext4").exists() {
            Box::pin(
                self.materialize_asset(
                    row,
                    spec.rootfs.as_ref().expected(
                        firemage_errors::Kind::Invalid,
                        "rootfs required for prepare/start",
                    )?,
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
            .hardware()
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
        self.hardware().seed_guest_environment(&row.id, hardware);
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
                .expected(firemage_errors::Kind::Conflict, {
                    format!("snapshot restore requires the original prepared {name}")
                })?;
            firemage_errors::ensure_state!(
                metadata.is_file(),
                "snapshot restore requires a regular prepared asset: {name}"
            );
        }
        Ok(())
    }
}
