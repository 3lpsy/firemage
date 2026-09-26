use crate::Runtime;
use firemage_wire::{VmKind, VmSpec};

impl Runtime {
    /// Persistent OCI guests and command overrides need the init that sources `workload.sh`.
    /// Jobs are exempt: a base that cannot run the workload is regenerated on the next start.
    pub(crate) fn ensure_workload_init(&self, id: &str, spec: &VmSpec) -> anyhow::Result<()> {
        if spec.is_seed_init_required()
            && !spec.kind().is_job()
            && self.directory(id).join("rootfs.ext4").try_exists()?
        {
            anyhow::ensure!(
                std::fs::read(self.directory(id).join("oci-init-version"))
                    .is_ok_and(|version| version == b"1\n"),
                "this prepared OCI disk predates configurable workloads; create a new VM for a command override or a Persistent OCI guest"
            );
        }
        Ok(())
    }
}

/// `firemage/workload.sh` for the managed OCI init. The guest protocol keeps its historical
/// mode names: `one-shot` for a Job and `keep-alive` for a Persistent VM.
pub(crate) fn script(kind: VmKind, command: Option<&[String]>) -> String {
    let mode = match kind {
        VmKind::Job => "one-shot",
        VmKind::Persistent => "keep-alive",
    };
    let mut script = format!("firemage_workload_mode='{mode}'\n");
    if let Some(command) = command {
        script += "set --";
        for argument in command {
            script += &format!(" '{}'", argument.replace('\'', "'\"'\"'"));
        }
        script += "\n";
    }
    script
}

#[cfg(test)]
#[path = "workload_tests.rs"]
mod tests;
