use crate::Runtime;

impl Runtime {
    pub(crate) async fn delete_mount_diagnostics(&self, mount: &str) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(mount)?;
        let guard = self.lock(&format!("mount-diagnostics:{mount}")).await;
        let root = self.config.data_dir().join("mount-diagnostics");
        let path = root.join(mount);
        crate::spawn_blocking_operation(move || {
            let _guard = guard;
            match std::fs::symlink_metadata(&path) {
                Ok(metadata) => {
                    anyhow::ensure!(
                        metadata.is_dir()
                            && !metadata.file_type().is_symlink()
                            && std::fs::canonicalize(&root)? == root,
                        "mount diagnostics parent was replaced"
                    );
                    std::fs::remove_dir_all(path)?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            anyhow::Ok(())
        })
        .await?
    }
}

impl Runtime {
    pub(crate) async fn delete_vm_mount_diagnostics(
        &self,
        vm: &str,
        mounts: &[firemage_mount_types::AttachmentDefinition],
    ) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(vm)?;
        for attachment in mounts {
            firemage_wire::ensure_asset_id(&attachment.mount_id)?;
            let guard = self
                .lock(&format!("mount-diagnostics:{}", attachment.mount_id))
                .await;
            let path = self
                .config
                .data_dir()
                .join("mount-diagnostics")
                .join(&attachment.mount_id)
                .join(format!("{vm}.json"));
            crate::spawn_blocking_operation(move || {
                let _guard = guard;
                match std::fs::remove_file(path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                }
            })
            .await??;
        }
        Ok(())
    }
}
