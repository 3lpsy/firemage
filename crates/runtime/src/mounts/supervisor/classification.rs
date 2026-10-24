use firemage_mount_types::MountErrorCode;
use firemage_mount_worker::{FailureKind, WorkerFailure};

pub(super) fn classify(error: &anyhow::Error) -> MountErrorCode {
    if error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(firemage_mount_types::is_mount_upgrade_required)
    }) {
        return MountErrorCode::RestartRequired;
    }
    if let Some(failure) = error.downcast_ref::<WorkerFailure>() {
        return failure_code(failure);
    }
    if error
        .downcast_ref::<tokio::time::error::Elapsed>()
        .is_some()
    {
        return MountErrorCode::SyncRetrying;
    }
    if let Some(failure) = error
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
        .and_then(|cause| cause.downcast_ref::<WorkerFailure>())
    {
        return failure_code(failure);
    }
    if error
        .downcast_ref::<firemage_mount_storage::SourceUnavailable>()
        .is_some()
    {
        return MountErrorCode::SourceUnavailable;
    }
    if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
        firemage_mount_worker::is_admission_deferred(error)
            || matches!(
                error.kind(),
                std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::ConnectionRefused
            )
    }) {
        MountErrorCode::SyncRetrying
    } else {
        MountErrorCode::BindingUnavailable
    }
}

pub(super) fn failure_code(failure: &WorkerFailure) -> MountErrorCode {
    match failure.kind {
        FailureKind::Retryable | FailureKind::Interrupted => MountErrorCode::SyncRetrying,
        FailureKind::SourceUnavailable => MountErrorCode::SourceUnavailable,
        FailureKind::RestartRequired => MountErrorCode::RestartRequired,
        FailureKind::ActionRequired => MountErrorCode::BindingUnavailable,
    }
}
