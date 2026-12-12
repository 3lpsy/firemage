use crate::{VmKind, VmSpec};
use firemage_guest_protocol::MainConfig;
use serde::{Deserialize, Serialize};

/// Main program settings for managed OCI guests. `mode` is read from older documents only;
/// the lifecycle now lives in `VmSpec::kind` and is never written back here.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    #[serde(default, rename = "mode", skip_serializing)]
    pub legacy_mode: Option<VmKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Runs the main program on a PTY that `vm attach` reaches as session `main`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tty: bool,
    /// Copies a TTY workload's output to the serial console; `false` keeps `serial.log` quiet.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub tty_serial: bool,
}

/// argv may carry credentials; only its length prints.
impl std::fmt::Debug for Workload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workload")
            .field("legacy_mode", &self.legacy_mode)
            .field(
                "command",
                &self
                    .command
                    .as_ref()
                    .map(|c| firemage_redact::Items(c.len())),
            )
            .field("tty", &self.tty)
            .field("tty_serial", &self.tty_serial)
            .finish()
    }
}

impl Default for Workload {
    fn default() -> Self {
        Self {
            legacy_mode: None,
            command: None,
            tty: false,
            tty_serial: true,
        }
    }
}

impl Workload {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(command) = &self.command {
            ensure_command(command)?;
        }
        firemage_errors::ensure_valid!(
            self.tty || self.tty_serial,
            "workload.tty_serial applies only with workload.tty"
        );
        Ok(())
    }

    /// Nothing but defaults, so normalization may drop it.
    pub fn is_empty(&self) -> bool {
        self.command.is_none() && !self.tty && self.tty_serial
    }

    /// The helper's `main` section; set only for a TTY workload.
    pub fn main_config(&self) -> Option<MainConfig> {
        self.tty.then_some(MainConfig {
            serial: self.tty_serial,
        })
    }

    /// Attaching is terminal access, so a TTY workload rides on `web_terminal`, and nothing is
    /// left to read serial input once the program's stdin is the PTY.
    pub(crate) fn ensure_tty(spec: &VmSpec) -> anyhow::Result<()> {
        if !spec.workload.as_ref().is_some_and(|workload| workload.tty) {
            return Ok(());
        }
        firemage_errors::ensure_valid!(
            spec.web_terminal.is_some(),
            "workload.tty needs web_terminal: attaching to the main process is terminal access"
        );
        firemage_errors::ensure_valid!(
            !spec.terminal,
            "terminal input has no reader when workload.tty is set; use vm attach"
        );
        Ok(())
    }
}

/// The main-process settings of a spec, for the helper and snapshot checks.
pub fn main_config(spec: &VmSpec) -> Option<MainConfig> {
    spec.workload.as_ref().and_then(Workload::main_config)
}

fn enabled() -> bool {
    true
}

fn is_enabled(value: &bool) -> bool {
    *value
}

/// Literal argv for the guest main program: bounded, NUL-free, nonempty program.
pub fn ensure_command(command: &[String]) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !command.is_empty()
            && command.len() <= 256
            && !command[0].is_empty()
            && command.iter().all(|arg| !arg.contains('\0'))
            && command.iter().map(String::len).sum::<usize>() <= 65536,
        "workload command needs 1-256 arguments, a nonempty program, no NUL, and at most 64 KiB"
    );
    Ok(())
}
