use crate::Runtime;
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
static METADATA: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(16)));
impl Runtime {
    /// Cancelled filesystem calls keep their slot until completion and discard their result.
    pub(crate) async fn mount_metadata_read<T: Send + 'static>(
        &self,
        cancelled: CancellationToken,
        deadline: tokio::time::Instant,
        operation: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let task = async {
            let permit = METADATA.clone().acquire_owned().await?;
            let cancellation = cancelled.clone();
            crate::spawn_blocking_operation(move || {
                let _permit = permit;
                anyhow::ensure!(
                    !cancellation.is_cancelled() && tokio::time::Instant::now() < deadline,
                    "mount metadata read cancelled or timed out"
                );
                let result = operation()?;
                anyhow::ensure!(
                    !cancellation.is_cancelled() && tokio::time::Instant::now() < deadline,
                    "mount metadata read cancelled or timed out"
                );
                Ok(result)
            })
            .await?
        };
        tokio::select! {
            _ = cancelled.cancelled() => anyhow::bail!("mount metadata read cancelled"),
            result = tokio::time::timeout_at(deadline, task) => result?,
        }
    }
}

#[cfg(test)]
#[path = "tests/metadata_tests.rs"]
mod tests;
