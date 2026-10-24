use crate::sessions::SessionExit;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The helper's local socket for the main workload's PTY; root only.
pub const MAIN_SOCKET: &str = "/run/firemage-shell/main.sock";
/// Largest frame on the local main link.
pub const MAX_MAIN_FRAME_BYTES: usize = 4096;
/// How long `--main` waits for `Done` after `Exited`; the helper's delivery budget stays under it.
pub const MAIN_DONE_WAIT: Duration = Duration::from_secs(5);

/// `firemage-guest --main` to the helper. `Register` carries the PTY master as `SCM_RIGHTS`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MainRequest {
    /// `program` is the workload's `program_summary`; the argv itself never crosses.
    Register { program: String },
    /// The workload was reaped; the helper answers `Done` once its last output is delivered.
    Exited { exit: SessionExit },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MainReply {
    Registered,
    Done,
    Error { message: String },
}
