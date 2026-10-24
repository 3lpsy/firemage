use crate::Runtime;
use firemage_wire::{VmSpec, VolumeDisk, VolumeView};
use std::os::unix::fs::MetadataExt;

impl Runtime {
    /// The VM's declared volumes with the host allocation of each disk. A disk deleted while this
    /// reads simply reports `None`, so no VM lock is taken.
    pub async fn volumes(&self, owner: &str, id: &str) -> anyhow::Result<Vec<VolumeView>> {
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let directory = self.directory(&row.id);
        let mut views = Vec::with_capacity(spec.volumes.len());
        for volume in spec.volumes {
            // Stored names passed validation on save; check again before joining a host path.
            firemage_wire::ensure_volume_name(&volume.name)?;
            let path = directory.join(volume.file_name());
            let disk = match tokio::fs::symlink_metadata(&path).await {
                Ok(metadata) => {
                    anyhow::ensure!(
                        metadata.is_file(),
                        "volume {} is not a regular file",
                        volume.name
                    );
                    Some(VolumeDisk {
                        capacity_bytes: metadata.len(),
                        allocated_bytes: metadata.blocks().saturating_mul(512),
                    })
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            views.push(VolumeView {
                name: volume.name,
                guest_path: volume.guest_path,
                size_mib: volume.size_mib,
                disk,
            });
        }
        Ok(views)
    }
}
