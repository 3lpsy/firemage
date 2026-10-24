use super::UpdateController;
use std::future::Future;

pub(crate) async fn signal(updates: UpdateController) {
    tokio::select! { _ = firemage_engine::shutdown_signal() => {}, _ = updates.stopped() => {} }
}
/// A stalled connection cannot leave an update indefinitely halfway through shutdown.
pub(crate) async fn drain<F>(updates: &UpdateController, future: F) -> anyhow::Result<()>
where
    F: Future<Output = std::io::Result<()>>,
{
    tokio::pin!(future);
    tokio::select! {
        result = &mut future => Ok(result?),
        _ = updates.stopped() => {
            tokio::time::timeout(std::time::Duration::from_secs(20), &mut future).await??;
            updates.drain_sessions().await
        }
    }
}
