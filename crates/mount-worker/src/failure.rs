use serde::{Deserialize, Serialize};
use std::{fmt, io};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureKind {
    Retryable,
    Interrupted,
    SourceUnavailable,
    RestartRequired,
    ActionRequired,
}

/// Captured with the operation result; later worker health cannot change its cause.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerFailure {
    pub kind: FailureKind,
    pub reconnect: bool,
    pub message: String,
}

impl WorkerFailure {
    pub(crate) fn from_error(error: &io::Error, reconnect: bool) -> Self {
        let kind = if firemage_mount_types::is_mount_upgrade_required(error) {
            FailureKind::RestartRequired
        } else if crate::source::is_unavailable(error) {
            FailureKind::SourceUnavailable
        } else if firemage_mount_sync::work_interruption_kind(error).is_some() {
            FailureKind::Interrupted
        } else if reconnect
            || firemage_mount_sync::is_changed(error)
            || matches!(
                error.kind(),
                io::ErrorKind::TimedOut
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::NotConnected
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::ConnectionRefused
            )
        {
            FailureKind::Retryable
        } else {
            FailureKind::ActionRequired
        };
        Self {
            kind,
            reconnect,
            message: error.to_string(),
        }
    }

    pub(crate) fn invalid(message: String) -> Self {
        Self {
            kind: FailureKind::ActionRequired,
            reconnect: false,
            message,
        }
    }
}

impl fmt::Display for WorkerFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for WorkerFailure {}
