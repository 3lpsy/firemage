use firemage_errors::{Expected, Kind};
use std::time::Instant;

/// Logs how a VM operation ended, inside its VM span: completed at info, refused by the
/// request or the VM's state at debug, failed at warn. `operation` leads each message.
pub(crate) fn log_outcome<T>(operation: &str, started: Instant, result: &anyhow::Result<T>) {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(_) => tracing::info!(elapsed_ms, "{operation} completed"),
        Err(error) if is_refusal(error) => {
            tracing::debug!(elapsed_ms, error = %format_args!("{error:#}"), "{operation} refused")
        }
        Err(error) => {
            tracing::warn!(elapsed_ms, error = %format_args!("{error:#}"), "{operation} failed")
        }
    }
}

/// A failure the caller can correct or the VM's current state refuses, not a fault.
pub(crate) fn is_refusal(error: &anyhow::Error) -> bool {
    matches!(
        Expected::kind_of(error),
        Some(
            Kind::Invalid | Kind::Unauthorized | Kind::Forbidden | Kind::NotFound | Kind::Conflict
        )
    )
}
