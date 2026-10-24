use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Creates each missing volume; an existing file must keep its declared size.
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
                    anyhow::ensure!(
                        metadata.len() == volume.size_mib * 1024 * 1024,
                        "volume {} holds {} MiB, not the declared {} MiB; volumes cannot be resized",
                        volume.name,
                        metadata.len() / (1024 * 1024),
                        volume.size_mib
                    );
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    firemage_assets::volume(&path, volume.size_mib, &volume.name).await?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}
