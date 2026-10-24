use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// A volume whose disk exists keeps its size and stays declared until `vm volume delete`.
    /// New volumes and new guest paths are free.
    pub(crate) fn ensure_volume_edit(
        &self,
        id: &str,
        previous: &VmSpec,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        for old in &previous.volumes {
            if !self.directory(id).join(old.file_name()).try_exists()? {
                continue;
            }
            let Some(new) = spec.volumes.iter().find(|volume| volume.name == old.name) else {
                anyhow::bail!(
                    "volume {} holds data; delete it with `firemage vm volume delete {} {}` first",
                    old.name,
                    previous.name,
                    old.name
                );
            };
            anyhow::ensure!(
                new.size_mib == old.size_mib,
                "volume {} cannot be resized; delete it with `firemage vm volume delete {} {}` to recreate it",
                old.name,
                previous.name,
                old.name
            );
        }
        Ok(())
    }
}
