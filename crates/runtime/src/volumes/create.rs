use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Creates each missing volume and grows a smaller existing disk to its declared size; the
    /// guest grows the filesystem when it mounts it. A disk never shrinks.
    pub(crate) async fn ensure_volumes(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        let directory = self.directory(id);
        for volume in &spec.volumes {
            let path = directory.join(volume.file_name());
            match tokio::fs::symlink_metadata(&path).await {
                Ok(metadata) => {
                    anyhow::ensure!(
                        metadata.is_file(),
                        "volume {} is not a regular file",
                        volume.name
                    );
                    let declared = volume.size_mib * 1024 * 1024;
                    firemage_errors::ensure_state!(
                        metadata.len() <= declared,
                        "volume {} holds {} MiB, more than the declared {} MiB; volumes cannot shrink",
                        volume.name,
                        metadata.len() / (1024 * 1024),
                        volume.size_mib
                    );
                    if metadata.len() < declared {
                        let file = tokio::fs::OpenOptions::new()
                            .write(true)
                            .open(&path)
                            .await?;
                        file.set_len(declared).await?;
                        tracing::info!(
                            vm = id,
                            log_source = "disk",
                            volume = %volume.name,
                            from_mib = metadata.len() / (1024 * 1024),
                            size_mib = volume.size_mib,
                            "volume disk grown"
                        );
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    firemage_assets::volume(&path, volume.size_mib, &volume.name).await?;
                    tracing::info!(
                        vm = id,
                        log_source = "disk",
                        volume = %volume.name,
                        size_mib = volume.size_mib,
                        "volume disk created"
                    );
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}
