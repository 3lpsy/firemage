use crate::Runtime;
use firemage_wire::VmSpec;
use sha2::{Digest, Sha256};

impl Runtime {
    pub(crate) fn ensure_mounts_frozen(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        if spec.mounts.is_empty() {
            return Ok(());
        }
        firemage_errors::ensure_state!(
            self.is_mount_restore_pending(id, spec)?,
            "mounted VM requires a snapshot captured with its workload frozen"
        );
        Ok(())
    }

    pub(crate) fn is_mount_restore_pending(&self, id: &str, spec: &VmSpec) -> anyhow::Result<bool> {
        match std::fs::read(self.directory(id).join("mounts-frozen")) {
            Ok(actual) => {
                firemage_errors::ensure_state!(
                    actual == freeze_identity(spec)?,
                    "frozen mount attachments changed"
                );
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
    pub(crate) fn record_mounts_frozen(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        firemage_config::write_private(
            &self.directory(id).join("mounts-frozen"),
            &freeze_identity(spec)?,
        )
    }
    pub(crate) fn clear_mounts_frozen(&self, id: &str) -> anyhow::Result<()> {
        match std::fs::remove_file(self.directory(id).join("mounts-frozen")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
fn freeze_identity(spec: &VmSpec) -> anyhow::Result<Vec<u8>> {
    let bindings: Vec<_> = spec
        .mounts
        .iter()
        .map(|mount| mount.data_binding())
        .collect();
    Ok(Sha256::digest(serde_json::to_vec(&bindings)?).to_vec())
}
