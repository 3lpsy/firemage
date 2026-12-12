use std::future::Future;
use tracing::Instrument;

/// Runs one mount phase of VM `vm` in its log under mount, logging the outcome and duration.
pub(super) async fn logged<T>(
    vm: &str,
    phase: &'static str,
    work: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    async {
        let started = std::time::Instant::now();
        tracing::debug!(phase, "mount phase started");
        let result = Box::pin(work).await;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match &result {
            Ok(_) => tracing::info!(phase, elapsed_ms, "mount phase finished"),
            Err(error) => tracing::error!(
                phase,
                elapsed_ms,
                error = %format_args!("{error:#}"),
                "mount phase failed"
            ),
        }
        result
    }
    .instrument(firemage_vm_log_layer::vm_span!(vm, Mount))
    .await
}
