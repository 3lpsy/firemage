use crate::Engine;
use std::time::Duration;

impl Engine {
    /// Background loop that refreshes every VM, then sleeps `interval` (the daemon's 5 s).
    pub fn spawn_refresh_loop(&self, interval: Duration) -> tokio::task::JoinHandle<()> {
        let runtime = self.runtime.clone();
        tokio::spawn(async move {
            loop {
                crate::refresh_all(&runtime).await;
                tokio::time::sleep(interval).await;
            }
        })
    }
}

/// Resolves on SIGINT or SIGTERM.
pub async fn shutdown_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("signal handler");
    tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
}
