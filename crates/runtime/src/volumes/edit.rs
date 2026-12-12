use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// A volume whose disk exists may grow but not shrink, and stays declared until
    /// `vm volume delete`. New volumes and new guest paths are free.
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
                return Err(firemage_errors::conflict!(
                    "volume {} holds data; delete it with `firemage vm volume delete {} {}` first",
                    old.name,
                    previous.name,
                    old.name
                ));
            };
            firemage_errors::ensure_valid!(
                new.size_mib >= old.size_mib,
                "volume {} cannot shrink; delete it with `firemage vm volume delete {} {}` to recreate it smaller",
                old.name,
                previous.name,
                old.name
            );
        }
        Ok(())
    }
}
