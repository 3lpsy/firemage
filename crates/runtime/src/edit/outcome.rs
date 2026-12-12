use super::{VmEdit, VmUpdateDeferred};

#[derive(Debug)]
pub struct VmRevisionConflict;
impl std::fmt::Display for VmRevisionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VM configuration changed; reload before saving")
    }
}
impl std::error::Error for VmRevisionConflict {}

/// Logs an edit's outcome: what changed and whether it applied live, a deferral with its
/// reason, a refusal at debug or a failure at warn.
pub(super) fn log_edit(started: std::time::Instant, result: &anyhow::Result<VmEdit>) {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(edit) if edit.fields.is_empty() => {
            tracing::debug!(elapsed_ms, "vm config unchanged")
        }
        Ok(edit) => tracing::info!(
            fields = ?edit.fields,
            live = edit.live,
            elapsed_ms,
            "vm config updated"
        ),
        Err(error) => match error.downcast_ref::<VmUpdateDeferred>() {
            Some(deferred) => tracing::info!(
                fields = ?deferred.fields,
                reason = %deferred.reason,
                "vm config update deferred"
            ),
            None if error.is::<VmRevisionConflict>() || crate::outcome::is_refusal(error) => {
                tracing::debug!(error = %format_args!("{error:#}"), "vm config update refused")
            }
            None => tracing::warn!(
                elapsed_ms,
                error = %format_args!("{error:#}"),
                "vm config update failed"
            ),
        },
    }
}
