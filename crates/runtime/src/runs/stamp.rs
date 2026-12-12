use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;
use sha2::{Digest, Sha256};

/// Digest of everything that materializes into the base disk and drive images. Seed inputs
/// (attachments, userdata, environment, network) rebuild every start and are deliberately absent.
pub(crate) fn base_stamp(spec: &VmSpec) -> anyhow::Result<String> {
    let inputs = json!({
        "rootfs": spec.rootfs,
        "command": spec.workload.as_ref().and_then(|w| w.command.as_ref()),
        "init": "4",
        "drives": spec.drives,
    });
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(&inputs)?)))
}

impl Runtime {
    fn stamp_path(&self, id: &str) -> std::path::PathBuf {
        self.directory(id).join("base-stamp")
    }
    fn is_seed_init_present(&self, id: &str) -> bool {
        std::fs::read(self.directory(id).join("oci-init-version"))
            .is_ok_and(|v| v == b"1\n" || v == b"3\n" || v == b"4\n")
    }
    /// Job start: a base matching the stamp is kept, an unstamped one is adopted unless the
    /// workload needs the newer init, and anything else is removed so `materialize_assets`
    /// rebuilds it. Earlier runs keep their own clones.
    pub(crate) async fn ensure_fresh_base(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        let dir = self.directory(id);
        tokio::fs::create_dir_all(&dir).await?;
        let stamp = base_stamp(spec)?;
        let current = tokio::fs::read_to_string(self.stamp_path(id)).await.ok();
        let keep = match current.as_deref().map(str::trim) {
            Some(existing) => existing == stamp,
            None => {
                !dir.join("rootfs.ext4").exists()
                    || !spec.is_seed_init_required()
                    || (self.is_seed_init_present(id)
                        && (spec.mounts.is_empty()
                            || std::fs::read(dir.join("oci-init-version"))
                                .is_ok_and(|v| v == b"3\n" || v == b"4\n")))
            }
        };
        if !keep {
            self.remove_base(id).await?;
        }
        firemage_config::write_private(&self.stamp_path(id), stamp.as_bytes())?;
        Ok(())
    }
    /// Records which spec an existing unstamped base came from, so a later edit that changes
    /// base inputs regenerates instead of adopting the old disk.
    pub(crate) fn ensure_base_stamp(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        if self.directory(id).join("rootfs.ext4").exists() && !self.stamp_path(id).exists() {
            firemage_config::write_private(&self.stamp_path(id), base_stamp(spec)?.as_bytes())?;
        }
        Ok(())
    }
    async fn remove_base(&self, id: &str) -> anyhow::Result<()> {
        let dir = self.directory(id);
        for name in ["rootfs.ext4", "oci-init-version"] {
            match tokio::fs::remove_file(dir.join(name)).await {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.remove_base_drives(id).await
    }
    pub(crate) async fn remove_base_drives(&self, id: &str) -> anyhow::Result<()> {
        let mut entries = tokio::fs::read_dir(self.directory(id)).await?;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("drive-") && name.ends_with(".img") {
                tokio::fs::remove_file(entry.path()).await?;
            }
        }
        Ok(())
    }
}
