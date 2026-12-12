use crate::Runtime;
use firemage_vm_log_layer::vm_span;
use firemage_wire::{Asset, VmSpec};
use tracing::Instrument;

impl Runtime {
    pub(crate) fn is_rootfs_growth_required(
        &self,
        id: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<bool> {
        if spec.kind().is_job() || !spec.is_managed_oci() {
            return Ok(false);
        }
        let path = self.directory(id).join("rootfs.ext4");
        match std::fs::symlink_metadata(&path) {
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        let Some(Asset::Oci { size_mib, .. }) = spec.rootfs else {
            unreachable!()
        };
        firemage_assets::is_ext4_growth_required(&path, size_mib)
    }

    /// Every cold launch checks the saved size before a VMM can open the disk.
    pub(crate) async fn ensure_rootfs_size(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if !self.is_rootfs_growth_required(&row.id, spec)? {
            return Ok(());
        }
        self.ensure_rootfs_size_limit(spec)?;
        self.ensure_stopped_process(row).await?;
        let Some(Asset::Oci { size_mib, .. }) = spec.rootfs else {
            unreachable!()
        };
        async {
            tracing::info!(size_mib, "growing the root disk");
            let started = std::time::Instant::now();
            let result = async {
                self.invalidate_raw_snapshots(&row.id)?;
                firemage_assets::grow_ext4(&self.directory(&row.id).join("rootfs.ext4"), size_mib)
                    .await
            }
            .await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match &result {
                Ok(()) => tracing::info!(size_mib, elapsed_ms, "root disk grown"),
                Err(error) => tracing::error!(
                    size_mib,
                    elapsed_ms,
                    error = %format_args!("{error:#}"),
                    "root disk growth failed"
                ),
            }
            result
        }
        .instrument(vm_span!(row.id, Disk))
        .await
    }

    pub(crate) fn ensure_rootfs_size_limit(&self, spec: &VmSpec) -> anyhow::Result<()> {
        if spec.security.mode == firemage_wire::IsolationMode::Jailed
            && let Some(Asset::Oci { size_mib, .. }) = spec.rootfs
        {
            crate::isolation::file_limit(
                spec,
                [size_mib * 1024 * 1024],
                self.config.serial_max_bytes(),
            )?;
        }
        Ok(())
    }

    pub(crate) fn rootfs_generation(&self, id: &str) -> anyhow::Result<Option<String>> {
        use std::{io::Read, os::unix::fs::OpenOptionsExt};
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.directory(id).join("rootfs-generation"))
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(
            file.metadata()?.is_file(),
            "root generation must be a regular file"
        );
        let mut value = String::new();
        file.take(64).read_to_string(&mut value)?;
        uuid::Uuid::parse_str(&value)?;
        Ok(Some(value))
    }

    // Publish before replacing or repairing any disk referenced by memory-only snapshots.
    pub(crate) fn invalidate_raw_snapshots(&self, id: &str) -> anyhow::Result<()> {
        crate::edit::durable_write(
            &self.directory(id).join("rootfs-generation"),
            uuid::Uuid::new_v4().to_string().as_bytes(),
        )?;
        tracing::debug!(
            vm = id,
            log_source = "snapshot",
            "memory snapshots invalidated by a disk change"
        );
        Ok(())
    }
}
