use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;

static METADATA: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(8)));

// Timed-out readers retain their slot until an in-flight filesystem call actually returns.
pub(crate) async fn read<T: Send + 'static>(
    operation: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let permit = METADATA
        .clone()
        .try_acquire_owned()
        .map_err(|_| firemage_errors::unavailable!("mount status metadata readers are busy"))?;
    crate::spawn_blocking_operation(move || {
        let _permit = permit;
        operation()
    })
    .await?
}
