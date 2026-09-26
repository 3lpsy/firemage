use crate::VmKind;
use serde::{Deserialize, Serialize};

/// Main program settings for managed OCI guests. `mode` is read from older documents only;
/// the lifecycle now lives in `VmSpec::kind` and is never written back here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    #[serde(default, rename = "mode", skip_serializing)]
    pub legacy_mode: Option<VmKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
}

impl Workload {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(command) = &self.command {
            ensure_command(command)?;
        }
        Ok(())
    }
}

/// Literal argv for the guest main program: bounded, NUL-free, nonempty program.
pub fn ensure_command(command: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !command.is_empty()
            && command.len() <= 256
            && !command[0].is_empty()
            && command.iter().all(|arg| !arg.contains('\0'))
            && command.iter().map(String::len).sum::<usize>() <= 65536,
        "workload command needs 1-256 arguments, a nonempty program, no NUL, and at most 64 KiB"
    );
    Ok(())
}
