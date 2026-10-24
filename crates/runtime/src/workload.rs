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
                self.prepared_init_version(id, spec).is_some_and(|version| {
                    matches!(
                        version.as_slice(),
                        b"1\n" | b"3\n" | b"4\n" | b"5\n" | b"6\n"
                    )
                }),
                "this prepared OCI disk predates configurable workloads; create a new VM for a command override or a Persistent OCI guest"
            );
        }
        Ok(())
    }
}

/// Runs a TTY workload under `firemage-guest --main`. Init and `mount-workload.sh` both source
/// the script, so the wrap is idempotent, and an empty command still reaches init's own check.
const TTY_WRAP: &str = r#"if [ "$#" -gt 0 ] && [ -n "$1" ] && [ "$1" != /firemage/input/firemage/firemage-guest ]; then
    set -- /firemage/input/firemage/firemage-guest --main -- "$@"
fi
"#;

/// `firemage/workload.sh` for the managed OCI init. The guest protocol keeps its historical
/// mode names: `one-shot` for a Job and `keep-alive` for a Persistent VM.
pub(crate) fn script(kind: VmKind, command: Option<&[String]>, tty: bool) -> String {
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
    if tty {
        script += TTY_WRAP;
    }
    script
}

#[cfg(test)]
#[path = "tests/workload_tests.rs"]
mod tests;
